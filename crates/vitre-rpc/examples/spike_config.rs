//! Live check for slice 2 of the Uni gateway (`apps/server-uni`): settings, keybindings and the
//! config stream, answered by the gateway itself.
//!
//! (a) The same calls are made to the Node server alone and to the gateway (with Node as its
//!     child), from the same Vitre home with the same files in it: `server.getConfig`,
//!     `server.getSettings`, `server.updateSettings`, `server.upsertKeybinding` and
//!     `server.removeKeybinding`, valid and not. Every answer must be the same (in
//!     `getConfig`, the providers' statuses and the auth descriptor's cookie name, which has
//!     the port in it, are left out), and so must the files and secrets they leave.
//! (b) A `subscribeServerConfig` subscriber of the gateway gets settings.json and
//!     keybindings.json edited by hand, one chunk per Ack.
//!
//! Run from the repo root, after building the gateway and `apps/server`:
//!   VITRE_GATEWAY=apps/server-uni/build/vitre-server cargo run -p vitre-rpc --example spike_config
//! Env: T3_SERVER_ENTRY, VITRE_NODE (Node for the direct run, `node` by default),
//! VITRE_SPIKE_HOME.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use vitre_rpc::envelope::CauseEncoded;
use vitre_rpc::{EnvironmentHttp, RpcError, RpcSession, StreamEvent};
use vitre_sidecar::{Sidecar, SidecarConfig};

const SETTINGS: &str = r#"{
  // Written by hand: comments, a trailing comma, legacy and unknown fields.
  "enableAssistantStreaming": false,
  "addProjectBaseDirectory": "  ~/code  ",
  "textGenerationModelSelection": {"provider": "claudeAgent", "model": "claude-haiku-4-5", "options": {"effort": " high ", "x": 3}},
  "providers": {"codex": {"binaryPath": ""}, "cursor": {"enabled": true}},
  "unknownKey": 1,
}
"#;

const KEYBINDINGS: &str = r#"[
  // A comment, entries Node skips with an issue, and a trailing comma.
  {"key": "mod+k", "command": "chat.new"},
  {"key": "mod+k"},
  {"key": "mod+l", "command": "nope"},
  {"key": "mod+m", "command": "chat.new", "when": "(("},
  {"key": "  mod+shift+x  ", "command": "script.build-1.run", "when": " a && !b "},
  5,
]
"#;

/// The calls of (a), in order.
fn calls() -> Vec<(&'static str, Value)> {
    vec![
        ("server.getConfig", json!({})),
        ("server.getSettings", json!({})),
        (
            "server.updateSettings",
            json!({"patch": {
                "enableAssistantStreaming": true,
                "providers": {"codex": {"binaryPath": "  /opt/codex  ", "customModels": ["m1", "m2"]}},
                "textGenerationModelSelection": {"options": [{"id": "fast", "value": true}]},
                "automaticGitFetchInterval": 60000,
                "unknown": 1
            }}),
        ),
        (
            "server.updateSettings",
            json!({"patch": {
                "providerInstances": {"codex_personal": {"driver": "codex", "displayName": " Personal ",
                    "environment": [{"name": "API_KEY", "value": "secret", "sensitive": true}, {"name": "X", "value": "1"}]}},
                "languageServers": [{"serverId": "rb", "displayName": "Ruby", "command": "solargraph", "extensions": ["RB", ".rake"], "languageId": "ruby"}],
                "knowledgeGraph": {"enabled": true, "retentionDays": 7}
            }}),
        ),
        (
            "server.updateSettings",
            json!({"patch": {"providers": {"codex": {"enabled": false}, "claudeAgent": {"enabled": false}, "grok": {"enabled": false}},
                "textGenerationModelSelection": {"instanceId": "codex", "model": "gpt-5"}}}),
        ),
        (
            "server.updateSettings",
            json!({"patch": {"autoCompactThresholdTokens": 5}}),
        ),
        (
            "server.updateSettings",
            json!({"patch": {"enableAssistantStreaming": "yes"}}),
        ),
        (
            "server.updateSettings",
            json!({"patch": {"defaultThreadEnvMode": "x"}}),
        ),
        (
            "server.updateSettings",
            json!({"patch": {"providerInstances": {"bad id": {"driver": "codex"}}}}),
        ),
        ("server.updateSettings", json!({})),
        ("server.getSettings", json!({})),
        (
            "server.upsertKeybinding",
            json!({"key": "mod+shift+k", "command": "chat.new", "when": "!terminalFocus"}),
        ),
        (
            "server.upsertKeybinding",
            json!({"key": "mod+alt+k", "command": "chat.new", "replace": {"key": "mod+shift+k", "command": "chat.new", "when": "!terminalFocus"}}),
        ),
        (
            "server.removeKeybinding",
            json!({"key": "mod+k", "command": "chat.new"}),
        ),
        (
            "server.upsertKeybinding",
            json!({"key": "", "command": "chat.new"}),
        ),
        (
            "server.upsertKeybinding",
            json!({"key": "mod+j", "command": "nope"}),
        ),
        ("server.getConfig", json!({})),
    ]
}

/// What a call gave, as JSON that can be compared.
fn outcome(result: Result<Value, RpcError>) -> Value {
    match result {
        Ok(value) => json!({"Success": value}),
        Err(RpcError::Failed { cause }) => {
            json!({"Failure": cause.into_iter().map(|reason| match reason {
            CauseEncoded::Fail { error } => json!({"Fail": error}),
            CauseEncoded::Die { defect } => json!({"Die": defect}),
            CauseEncoded::Interrupt { .. } => json!("Interrupt"),
        }).collect::<Vec<_>>()})
        }
        Err(other) => json!({"Error": other.to_string()}),
    }
}

/// The parts of a config that differ between two runs for reasons of their own: provider
/// statuses carry check times, and the auth descriptor's cookie name has the server's port.
fn comparable(mut value: Value) -> Value {
    if let Some(config) = value.pointer_mut("/Success")
        && config.get("providers").is_some()
    {
        config["providers"] = json!("(not compared)");
        config["auth"]["sessionCookieName"] = json!("(not compared)");
    }
    value
}

fn reset_home(home: &Path) -> anyhow::Result<()> {
    let userdata = home.join("userdata");
    std::fs::create_dir_all(&userdata)?;
    std::fs::write(userdata.join("settings.json"), SETTINGS)?;
    std::fs::write(userdata.join("keybindings.json"), KEYBINDINGS)?;
    let secrets = userdata.join("secrets");
    if let Ok(entries) = std::fs::read_dir(&secrets) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("provider-env-")
            {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

/// The files the calls leave: settings.json, keybindings.json and the provider secrets.
fn files(home: &Path) -> anyhow::Result<Vec<(String, String)>> {
    let userdata = home.join("userdata");
    let mut out = vec![
        (
            "settings.json".to_string(),
            std::fs::read_to_string(userdata.join("settings.json"))?,
        ),
        (
            "keybindings.json".to_string(),
            std::fs::read_to_string(userdata.join("keybindings.json"))?,
        ),
    ];
    let mut secrets: Vec<_> = std::fs::read_dir(userdata.join("secrets"))?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("provider-env-"))
        .map(|e| e.path())
        .collect();
    secrets.sort();
    for path in secrets {
        out.push((
            path.file_name().unwrap().to_string_lossy().into_owned(),
            std::fs::read_to_string(&path)?,
        ));
    }
    Ok(out)
}

async fn connect(sidecar: &Sidecar) -> anyhow::Result<RpcSession> {
    let http = EnvironmentHttp::new(sidecar.http_base_url());
    let token = http
        .exchange_bootstrap_token(&sidecar.bootstrap_token)
        .await?;
    let ticket = http.websocket_ticket(&token.access_token).await?;
    Ok(RpcSession::connect(&http.ws_url(&ticket)).await?)
}

fn start(node_binary: &str, entry: &Path, home: &Path) -> anyhow::Result<Sidecar> {
    let config = SidecarConfig {
        node_binary: node_binary.to_string(),
        server_entry: entry.to_path_buf(),
        t3_home: home.to_path_buf(),
        fixed_port: None,
    };
    let mut sidecar = Sidecar::spawn(&config)?;
    sidecar.wait_ready(Duration::from_secs(90))?;
    Ok(sidecar)
}

async fn run_calls(session: &RpcSession) -> Vec<Value> {
    let mut out = vec![];
    for (tag, payload) in calls() {
        out.push(comparable(outcome(session.call(tag, payload).await)));
    }
    out
}

/// The next chunk within `secs`.
async fn next_values(
    stream: &mut vitre_rpc::Subscription,
    secs: u64,
) -> anyhow::Result<Vec<Value>> {
    match tokio::time::timeout(Duration::from_secs(secs), stream.next()).await {
        Ok(Some(StreamEvent::Values(values))) => Ok(values),
        Ok(Some(StreamEvent::Completed(result))) => {
            anyhow::bail!("the config stream ended: {result:?}")
        }
        Ok(None) => anyhow::bail!("the config stream's channel closed"),
        Err(_) => anyhow::bail!("no chunk within {secs} s"),
    }
}

/// Reads chunks, acknowledging each, until one has an event of `kind` for which `wanted`
/// holds.
async fn wait_for(
    stream: &mut vitre_rpc::Subscription,
    kind: &str,
    wanted: impl Fn(&Value) -> bool,
    ack: bool,
) -> anyhow::Result<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        anyhow::ensure!(!left.is_zero(), "no {kind} event that matched within 15 s");
        let values = next_values(stream, left.as_secs().max(1)).await?;
        let found = values
            .iter()
            .find(|v| v["type"] == kind && wanted(v))
            .cloned();
        if let Some(event) = found {
            if ack {
                stream.ack()?;
            }
            return Ok(event);
        }
        stream.ack()?;
    }
}

async fn check_stream(session: &RpcSession, home: &Path) -> anyhow::Result<()> {
    let settings_path = home.join("userdata/settings.json");
    let keybindings_path = home.join("userdata/keybindings.json");
    let expected = session.call("server.getSettings", json!({})).await?;
    let mut stream = session.subscribe("subscribeServerConfig", json!({}))?;
    let first = next_values(&mut stream, 30).await?;
    anyhow::ensure!(
        first.first().is_some_and(|v| v["type"] == "snapshot"),
        "the stream did not start with a snapshot: {first:?}"
    );
    anyhow::ensure!(
        first[0]["config"]["settings"] == expected,
        "the snapshot's settings are not getSettings'"
    );
    anyhow::ensure!(
        first[0]["config"]["providers"].is_array(),
        "the snapshot has no providers from Node"
    );
    stream.ack()?;
    println!("[config-spike] (b) snapshot with the gateway's settings and Node's providers");

    std::fs::write(
        &settings_path,
        "{\"addProjectBaseDirectory\": \"/edited/by/hand\"}\n",
    )?;
    let event = wait_for(
        &mut stream,
        "settingsUpdated",
        |v| v["payload"]["settings"]["addProjectBaseDirectory"] == "/edited/by/hand",
        false,
    )
    .await?;
    anyhow::ensure!(event["payload"]["settings"]["enableAssistantStreaming"] == true);
    println!("[config-spike] (b) an edit to settings.json by hand reached the subscriber");

    // Not acknowledged yet: a second edit must wait for the Ack.
    std::fs::write(
        &settings_path,
        "{\"addProjectBaseDirectory\": \"/edited/again\"}\n",
    )?;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    anyhow::ensure!(
        stream.try_next().is_none(),
        "a chunk arrived before the previous one was acknowledged"
    );
    stream.ack()?;
    wait_for(
        &mut stream,
        "settingsUpdated",
        |v| v["payload"]["settings"]["addProjectBaseDirectory"] == "/edited/again",
        true,
    )
    .await?;
    println!("[config-spike] (b) one chunk per Ack");

    std::fs::write(
        &keybindings_path,
        "[{\"key\": \"mod+shift+y\", \"command\": \"chat.new\"}, {\"key\": \"mod+y\"}]\n",
    )?;
    let event = wait_for(
        &mut stream,
        "keybindingsUpdated",
        |v| {
            v["payload"]["keybindings"]
                .as_array()
                .is_some_and(|k| k.iter().any(|r| r["shortcut"]["key"] == "y"))
        },
        true,
    )
    .await?;
    anyhow::ensure!(
        event["payload"]["issues"][0]["index"] == 1,
        "the bad entry has no issue: {}",
        event["payload"]["issues"]
    );
    println!("[config-spike] (b) an edit to keybindings.json by hand reached the subscriber");

    stream.interrupt()?;
    match tokio::time::timeout(Duration::from_secs(5), stream.next()).await {
        Ok(Some(StreamEvent::Completed(Err(RpcError::Failed { cause }))))
            if cause
                .iter()
                .any(|c| matches!(c, CauseEncoded::Interrupt { .. })) => {}
        other => anyhow::bail!("Interrupt was not answered with an interrupted Exit: {other:?}"),
    }
    println!("[config-spike] (b) Interrupt ends the stream");
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let entry = PathBuf::from(
        std::env::var("T3_SERVER_ENTRY").unwrap_or_else(|_| "apps/server/dist/bin.mjs".into()),
    );
    anyhow::ensure!(entry.exists(), "server entry {entry:?} not found");
    let gateway = std::env::var("VITRE_GATEWAY")
        .unwrap_or_else(|_| "apps/server-uni/build/vitre-server".into());
    let gateway = std::fs::canonicalize(&gateway)?;
    let node = std::env::var("VITRE_NODE").unwrap_or_else(|_| "node".into());
    let home = std::env::var("VITRE_SPIKE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::temp_dir().join(format!("vitre-spike-config-{}", std::process::id()))
        });

    // (a) Node alone, then the gateway, from the same files.
    reset_home(&home)?;
    let sidecar = start(&node, &entry, &home)?;
    let session = connect(&sidecar).await?;
    let from_node = run_calls(&session).await;
    drop(session);
    sidecar.shutdown();
    let node_files = files(&home)?;
    println!(
        "[config-spike] Node alone answered {} calls",
        from_node.len()
    );

    reset_home(&home)?;
    let sidecar = start(gateway.to_str().unwrap(), &entry, &home)?;
    let outcome = async {
        let session = connect(&sidecar).await?;
        let from_gateway = run_calls(&session).await;
        let gateway_files = files(&home)?;
        let mut differences = 0;
        for (i, ((tag, _), (a, b))) in calls().iter().zip(from_node.iter().zip(&from_gateway)).enumerate() {
            if a != b {
                differences += 1;
                println!("[config-spike] call {i} ({tag}) differs:\n  node:    {a}\n  gateway: {b}");
            }
        }
        for ((name, a), (_, b)) in node_files.iter().zip(&gateway_files) {
            if a != b {
                differences += 1;
                println!("[config-spike] {name} differs:\n  node:    {a}\n  gateway: {b}");
            }
        }
        anyhow::ensure!(
            node_files.len() == gateway_files.len(),
            "Node left {} files, the gateway {}",
            node_files.len(),
            gateway_files.len()
        );
        anyhow::ensure!(differences == 0, "{differences} answers or files differ");
        println!(
            "[config-spike] (a) the gateway answered all {} calls as Node did, and left the same {} files",
            from_gateway.len(),
            gateway_files.len()
        );
        check_stream(&session, &home).await
    }
    .await;
    sidecar.shutdown();
    outcome?;
    println!("[config-spike] PASS");
    Ok(())
}
