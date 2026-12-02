//! Live check for the Uni gateway (`apps/server-uni`): boots it the way the app boots the
//! sidecar and asserts each part of the strangler path, failing on the first that breaks:
//!
//! (a) `server.probe`, which the gateway answers natively;
//! (b) `server.getTraceDiagnostics`, which it forwards to its Node child;
//! (c) `orchestration.subscribeShell`, a stream paced by Acks through the gateway;
//! (d) `Interrupt` of that stream, answered with an interrupted `Exit`;
//! plus the native HTTP routes and a refused `/ws` upgrade. Shutdown (e) is checked by
//! `apps/server-uni/scripts/integration.sh`, which watches the processes.
//!
//! Run from the repo root, after building the gateway and `apps/server`:
//!   VITRE_SIDECAR_BINARY=apps/server-uni/build/vitre-server \
//!     cargo run -p vitre-rpc --example spike_gateway
//! or with `VITRE_NODE=apps/server-uni/build/vitre-server`, which runs the gateway in Node's
//! place with `T3_SERVER_ENTRY` as its argument.
//! Env: T3_SERVER_ENTRY, VITRE_NODE, VITRE_SPIKE_HOME as for the other spikes.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;
use vitre_rpc::{EnvironmentHttp, RpcError, RpcSession, StreamEvent};
use vitre_sidecar::{Sidecar, SidecarConfig};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let server_entry = PathBuf::from(
        std::env::var("T3_SERVER_ENTRY").unwrap_or_else(|_| "apps/server/dist/bin.mjs".into()),
    );
    anyhow::ensure!(
        server_entry.exists(),
        "server entry {server_entry:?} not found"
    );
    let config = SidecarConfig {
        node_binary: std::env::var("VITRE_NODE").unwrap_or_else(|_| "node".into()),
        server_entry,
        t3_home: std::env::var("VITRE_SPIKE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                std::env::temp_dir().join(format!("vitre-spike-gateway-{}", std::process::id()))
            }),
        fixed_port: None,
    };
    let mut sidecar = Sidecar::spawn(&config)?;
    sidecar.wait_ready(Duration::from_secs(90))?;
    println!("[gateway-spike] ready on 127.0.0.1:{}", sidecar.port);
    let outcome = run(&sidecar).await;
    sidecar.shutdown();
    outcome?;
    println!("[gateway-spike] PASS");
    Ok(())
}

async fn run(sidecar: &Sidecar) -> anyhow::Result<()> {
    let http = EnvironmentHttp::new(sidecar.http_base_url());
    let client = reqwest::Client::new();

    let descriptor: serde_json::Value = client
        .get(format!("{}/.well-known/t3/environment", http.base_url))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    anyhow::ensure!(
        descriptor["environmentId"]
            .as_str()
            .is_some_and(|id| !id.is_empty()),
        "descriptor without an environment id: {descriptor}"
    );
    println!(
        "[gateway-spike] descriptor OK (serverVersion {})",
        descriptor["serverVersion"]
    );

    let token = http
        .exchange_bootstrap_token(&sidecar.bootstrap_token)
        .await?;
    anyhow::ensure!(
        token.token_type == "Bearer",
        "token type {}",
        token.token_type
    );
    let bundled = token
        .websocket_ticket
        .clone()
        .ok_or_else(|| anyhow::anyhow!("no bundled websocket ticket"))?;
    let wrong = http.exchange_bootstrap_token("not-the-token").await;
    anyhow::ensure!(
        matches!(wrong, Err(RpcError::HttpStatus { status: 401, .. })),
        "a wrong bootstrap token was not refused with 401: {wrong:?}"
    );
    let ticket = http.websocket_ticket(&token.access_token).await?;
    println!("[gateway-spike] token exchange, bundled and fresh tickets OK");

    let refused = RpcSession::connect(&http.ws_url("bad.ticket")).await;
    anyhow::ensure!(refused.is_err(), "a bad ticket opened /ws");
    let session = RpcSession::connect(&http.ws_url(&bundled.ticket)).await?;
    drop(session);
    let session = RpcSession::connect(&http.ws_url(&ticket)).await?;
    println!("[gateway-spike] /ws refuses a bad ticket and accepts both good ones");

    let probe = session.call("server.probe", json!({})).await?;
    anyhow::ensure!(probe == json!({}), "server.probe answered {probe}");
    println!("[gateway-spike] (a) native server.probe OK: {probe}");

    let diagnostics = session
        .call("server.getTraceDiagnostics", json!({}))
        .await?;
    anyhow::ensure!(
        diagnostics.is_object(),
        "server.getTraceDiagnostics answered {diagnostics}"
    );
    println!("[gateway-spike] (b) proxied server.getTraceDiagnostics OK");

    // Native since slice 2, with parts of its answer asked of Node.
    let config = session.call("server.getConfig", json!({})).await?;
    for key in ["environment", "settings", "providers", "keybindings"] {
        anyhow::ensure!(config.get(key).is_some(), "server.getConfig has no `{key}`");
    }
    println!("[gateway-spike] native server.getConfig OK");

    let latency = session.ping(Duration::from_secs(5)).await?;
    println!("[gateway-spike] ping/pong OK ({latency:?})");

    let mut shell = session.subscribe(
        "orchestration.subscribeShell",
        json!({ "requestCompletionMarker": true }),
    )?;
    let mut chunks = 0;
    let mut synchronized = false;
    while !synchronized {
        match tokio::time::timeout(Duration::from_secs(15), shell.next()).await {
            Ok(Some(StreamEvent::Values(values))) => {
                chunks += 1;
                synchronized = values
                    .iter()
                    .any(|value| value["kind"].as_str() == Some("synchronized"));
                if chunks == 1 {
                    tokio::time::sleep(Duration::from_millis(800)).await;
                    anyhow::ensure!(
                        shell.try_next().is_none(),
                        "a second chunk arrived before the first was acked"
                    );
                }
                shell.ack()?;
            }
            Ok(Some(StreamEvent::Completed(result))) => {
                anyhow::bail!("the shell stream ended early: {result:?}")
            }
            Ok(None) => anyhow::bail!("the shell stream's channel closed"),
            Err(_) => anyhow::bail!("no synchronized marker within 15 s ({chunks} chunks)"),
        }
    }
    println!("[gateway-spike] (c) subscribeShell with Ack pacing OK ({chunks} chunks)");

    shell.interrupt()?;
    match tokio::time::timeout(Duration::from_secs(5), shell.next()).await {
        Ok(Some(StreamEvent::Completed(Err(RpcError::Failed { cause }))))
            if cause.iter().any(|reason| {
                matches!(reason, vitre_rpc::envelope::CauseEncoded::Interrupt { .. })
            }) =>
        {
            println!("[gateway-spike] (d) Interrupt OK: {cause:?}");
        }
        other => anyhow::bail!("Interrupt was not answered with an interrupted Exit: {other:?}"),
    }

    // The connection still serves both paths after the stream ended.
    anyhow::ensure!(session.call("server.probe", json!({})).await? == json!({}));
    let settings = session.call("server.getSettings", json!({})).await?;
    anyhow::ensure!(
        settings.is_object(),
        "server.getSettings answered {settings}"
    );
    println!("[gateway-spike] the connection serves on after the interrupt");
    Ok(())
}
