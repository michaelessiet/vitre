//! Live check for slice 4 of the Uni gateway (`apps/server-uni`): the VCS methods.
//!
//! (a) The same calls are made to the Node server alone and to the gateway (with Node as its
//!     child), from the same Vitre home and the same seeded repositories, every commit made at
//!     the same time so that every object id is the same: `vcs.refreshStatus`, `vcs.listRefs`,
//!     `vcs.getFileStatuses`, `vcs.getFileBaseline`, `review.getDiffPreview`, `vcs.createRef`,
//!     `vcs.switchRef`, `vcs.pull`, `vcs.init` and `vcs.removeWorktree`, valid and not. The
//!     repositories: a clone with every kind of change (edits, a binary file, a staged rename, a
//!     deletion, untracked files), clean clones behind their remote, a detached HEAD, a branch
//!     that diverged, linked worktrees, a repository with no commits, a plain folder and a
//!     missing one; the remote is a bare repository on disk. Every answer must be the same,
//!     `generatedAt` aside; the refs of every repository must end the same.
//! (b) A `subscribeVcsStatus` subscriber, of Node and of the gateway, gets a snapshot (the
//!     same), then the working tree's change after `vcs.refreshStatus`; then
//!     `git.runStackedAction` (forwarded by the gateway) commits and pushes to the bare remote
//!     with the same progress, and the subscriber sees the clean, pushed branch; Interrupt ends
//!     it.
//!
//! Nothing reaches GitHub: the remote is a local path, which has no hosting provider, so no
//! pull request is looked up or opened (`scripts/integration.sh` also puts a `gh` that fails on
//! PATH).
//!
//! Run from the repo root, after building the gateway and `apps/server`:
//!   VITRE_GATEWAY=apps/server-uni/build/vitre-server cargo run -p vitre-rpc --example spike_vcs
//! Env: T3_SERVER_ENTRY, VITRE_NODE (Node for the direct run, `node` by default),
//! VITRE_SPIKE_HOME (outside any git repository: the plain folder must not be in one),
//! VITRE_SPIKE_DUMP=1 to print Node's answers and stop.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};
use vitre_rpc::envelope::CauseEncoded;
use vitre_rpc::{EnvironmentHttp, RpcError, RpcSession, StreamEvent};
use vitre_sidecar::{Sidecar, SidecarConfig};

/// Every seeded commit's time, so that both runs make the same object ids.
const SEEDED_AT: &str = "2026-01-01T00:00:00Z";

fn write(root: &Path, rel: &str, contents: &[u8]) -> anyhow::Result<()> {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(&p, contents)?;
    Ok(())
}

fn git(dir: &Path, args: &[&str]) -> anyhow::Result<()> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "spike")
        .env("GIT_AUTHOR_EMAIL", "spike@example.invalid")
        .env("GIT_COMMITTER_NAME", "spike")
        .env("GIT_COMMITTER_EMAIL", "spike@example.invalid")
        .env("GIT_AUTHOR_DATE", SEEDED_AT)
        .env("GIT_COMMITTER_DATE", SEEDED_AT)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()?;
    anyhow::ensure!(
        out.status.success(),
        "git {args:?} in {dir:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

fn git_out(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("git").args(args).current_dir(dir).output()?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A clone of the remote, with an identity of its own for the commits the server makes.
fn clone(base: &Path, name: &str) -> anyhow::Result<PathBuf> {
    git(base, &["clone", "-q", "remote.git", name])?;
    let dir = base.join(name);
    git(&dir, &["config", "user.name", "spike"])?;
    git(&dir, &["config", "user.email", "spike@example.invalid"])?;
    git(&dir, &["config", "commit.gpgsign", "false"])?;
    Ok(dir)
}

const BINARY_A: &[u8] = &[0x89, b'P', b'N', b'G', 0, 1, 2, 3, 0, 0, 0xff, 0xfe];
const BINARY_B: &[u8] = &[0x89, b'P', b'N', b'G', 0, 9, 9, 9, 0, 0, 0xff, 0xfe, 7];

/// The repositories, made afresh under `base` (the server's worktrees folder).
fn seed(base: &Path) -> anyhow::Result<()> {
    if base.exists() {
        std::fs::remove_dir_all(base)?;
    }
    std::fs::create_dir_all(base)?;
    git(base, &["init", "-q", "--bare", "-b", "main", "remote.git"])?;
    let main = clone(base, "main")?;
    write(&main, "README.md", b"# Spike\n\nA repository.\n")?;
    write(&main, "src/a.txt", b"one\n")?;
    write(&main, "src/b.txt", b"bee\n")?;
    write(&main, "old.txt", b"a file to rename\nwith two lines\n")?;
    write(&main, "gone.txt", b"to be deleted\n")?;
    write(&main, "logo.bin", BINARY_A)?;
    write(&main, ".gitignore", b"*.log\n")?;
    git(&main, &["add", "-A"])?;
    git(&main, &["commit", "-q", "-m", "first"])?;
    git(&main, &["push", "-q", "-u", "origin", "main"])?;
    git(&main, &["checkout", "-q", "-b", "feature"])?;
    write(&main, "feature.txt", b"a feature\n")?;
    git(&main, &["add", "-A"])?;
    git(&main, &["commit", "-q", "-m", "feature"])?;
    git(&main, &["push", "-q", "-u", "origin", "feature"])?;
    git(&main, &["checkout", "-q", "main"])?;

    for name in ["clone", "behind", "detached", "diverged", "stack"] {
        clone(base, name)?;
    }
    git(&base.join("detached"), &["checkout", "-q", "--detach"])?;
    let diverged = base.join("diverged");
    write(&diverged, "diverged.txt", b"only here\n")?;
    git(&diverged, &["add", "-A"])?;
    git(&diverged, &["commit", "-q", "-m", "diverged"])?;
    git(
        &base.join("stack"),
        &["checkout", "-q", "-b", "stack-topic"],
    )?;

    // A second commit on the remote: the clones are now behind it.
    write(&main, "src/a.txt", b"one\ntwo\n")?;
    git(&main, &["commit", "-q", "-am", "second"])?;
    git(&main, &["push", "-q"])?;

    git(
        &main,
        &["worktree", "add", "-q", "../wt", "-b", "wt-branch"],
    )?;
    let wt = base.join("wt");
    write(&wt, "wt.txt", b"in the worktree\n")?;
    git(&wt, &["add", "-A"])?;
    git(&wt, &["commit", "-q", "-m", "worktree"])?;
    git(
        &main,
        &["worktree", "add", "-q", "../wt2", "-b", "wt2-branch"],
    )?;
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "../wt-dirty",
            "-b",
            "wt-dirty-branch",
        ],
    )?;
    write(&base.join("wt-dirty"), "scratch.txt", b"not committed\n")?;

    // Every kind of change in `main`.
    write(&main, "src/a.txt", b"one\ntwo changed\nthree\n")?;
    write(&main, "README.md", b"#   Spike\n\nA  repository.\n")?;
    write(&main, "logo.bin", BINARY_B)?;
    git(&main, &["mv", "old.txt", "renamed.txt"])?;
    std::fs::remove_file(main.join("gone.txt"))?;
    write(&main, "new.txt", b"untracked\n")?;
    write(&main, "new.bin", BINARY_B)?;
    write(&main, "dir with space/file.txt", b"spaced\n")?;
    write(&main, "debug.log", b"ignored\n")?;

    let empty = base.join("empty");
    std::fs::create_dir_all(&empty)?;
    git(&empty, &["init", "-q", "-b", "main"])?;
    write(&empty, "a.txt", b"never committed\n")?;

    write(&base.join("plain"), "notes.txt", b"not a repository\n")?;
    std::fs::create_dir_all(base.join("init-me"))?;
    Ok(())
}

fn calls(base: &Path) -> Vec<(&'static str, Value)> {
    let p = |name: &str| base.join(name).to_string_lossy().into_owned();
    let (main, clone, behind, detached, diverged) = (
        p("main"),
        p("clone"),
        p("behind"),
        p("detached"),
        p("diverged"),
    );
    let (wt, wt2, wt_dirty, empty, plain, missing) = (
        p("wt"),
        p("wt2"),
        p("wt-dirty"),
        p("empty"),
        p("plain"),
        p("missing"),
    );
    let src = p("main/src");
    let mut c: Vec<(&'static str, Value)> = vec![];
    for cwd in [
        &main, &clone, &behind, &detached, &diverged, &wt, &wt_dirty, &empty, &plain, &missing,
        &src,
    ] {
        c.push(("vcs.refreshStatus", json!({"cwd": cwd})));
    }
    c.push(("vcs.refreshStatus", json!({})));
    for payload in [
        json!({"cwd": main}),
        json!({"cwd": main, "query": "feat"}),
        json!({"cwd": main, "query": " wt "}),
        json!({"cwd": main, "refKind": "local"}),
        json!({"cwd": main, "refKind": "remote"}),
        json!({"cwd": main, "includeMatchingRemoteRefs": true}),
        json!({"cwd": main, "limit": 2}),
        json!({"cwd": main, "cursor": 2, "limit": 2}),
        json!({"cwd": main, "cursor": 99}),
        json!({"cwd": detached}),
        json!({"cwd": wt}),
        json!({"cwd": empty}),
        json!({"cwd": plain}),
        json!({"cwd": missing}),
        json!({"cwd": main, "cursor": -1}),
        json!({"cwd": main, "refKind": "tags"}),
        json!({"cwd": main, "limit": 0}),
    ] {
        c.push(("vcs.listRefs", payload));
    }
    for cwd in [&main, &src, &wt_dirty, &detached, &empty, &plain, &missing] {
        c.push(("vcs.getFileStatuses", json!({"cwd": cwd})));
    }
    for (cwd, rel) in [
        (&main, "src/a.txt"),
        (&main, "README.md"),
        (&main, "logo.bin"),
        (&main, "renamed.txt"),
        (&main, "gone.txt"),
        (&main, "new.txt"),
        (&main, "dir with space/file.txt"),
        (&main, "nope.txt"),
        (&main, "../escape.txt"),
        (&main, "/etc/hostname"),
        (&src, "a.txt"),
        (&wt, "wt.txt"),
        (&detached, "src/a.txt"),
        (&empty, "a.txt"),
        (&plain, "notes.txt"),
        (&missing, "a.txt"),
    ] {
        c.push((
            "vcs.getFileBaseline",
            json!({"cwd": cwd, "relativePath": rel}),
        ));
    }
    for payload in [
        json!({"cwd": main}),
        json!({"cwd": main, "ignoreWhitespace": true}),
        json!({"cwd": main, "baseRef": "feature"}),
        json!({"cwd": main, "baseRef": "no-such-ref"}),
        json!({"cwd": wt}),
        json!({"cwd": wt_dirty}),
        json!({"cwd": src}),
        json!({"cwd": detached}),
        json!({"cwd": diverged}),
        json!({"cwd": empty}),
        json!({"cwd": plain}),
        json!({"cwd": missing}),
        json!({"cwd": "/"}),
        json!({"cwd": format!("{main}/../../..")}),
    ] {
        c.push(("review.getDiffPreview", payload));
    }
    c.extend([
        ("vcs.createRef", json!({"cwd": main, "refName": "made"})),
        ("vcs.createRef", json!({"cwd": main, "refName": "made"})),
        (
            "vcs.createRef",
            json!({"cwd": main, "refName": "bad..name"}),
        ),
        (
            "vcs.createRef",
            json!({"cwd": clone, "refName": "made-and-switched", "switchRef": true}),
        ),
        ("vcs.createRef", json!({"cwd": plain, "refName": "x"})),
        ("vcs.createRef", json!({"cwd": empty, "refName": "x"})),
        ("vcs.switchRef", json!({"cwd": clone, "refName": "main"})),
        ("vcs.switchRef", json!({"cwd": clone, "refName": "feature"})),
        ("vcs.switchRef", json!({"cwd": clone, "refName": "nope"})),
        ("vcs.switchRef", json!({"cwd": main, "refName": "feature"})),
        ("vcs.switchRef", json!({"cwd": missing, "refName": "main"})),
        ("vcs.listRefs", json!({"cwd": clone})),
        ("vcs.pull", json!({"cwd": behind})),
        ("vcs.pull", json!({"cwd": behind})),
        ("vcs.pull", json!({"cwd": detached})),
        ("vcs.pull", json!({"cwd": diverged})),
        ("vcs.pull", json!({"cwd": clone})),
        ("vcs.pull", json!({"cwd": empty})),
        ("vcs.pull", json!({"cwd": plain})),
        ("vcs.pull", json!({})),
        ("vcs.refreshStatus", json!({"cwd": behind})),
        ("vcs.init", json!({"cwd": p("init-me")})),
        ("vcs.init", json!({"cwd": p("init-me")})),
        ("vcs.init", json!({"cwd": missing})),
        ("vcs.init", json!({"cwd": plain, "kind": "jj"})),
        ("vcs.init", json!({"cwd": plain, "kind": "unknown"})),
        ("vcs.init", json!({"cwd": plain, "kind": "svn"})),
        ("vcs.refreshStatus", json!({"cwd": p("init-me")})),
        ("vcs.removeWorktree", json!({"cwd": main, "path": wt2})),
        ("vcs.removeWorktree", json!({"cwd": main, "path": wt2})),
        ("vcs.removeWorktree", json!({"cwd": main, "path": wt_dirty})),
        (
            "vcs.removeWorktree",
            json!({"cwd": main, "path": wt_dirty, "force": true}),
        ),
        ("vcs.removeWorktree", json!({"cwd": plain, "path": wt})),
        ("vcs.listRefs", json!({"cwd": main})),
    ]);
    c
}

/// An answer as compared: `generatedAt` left out.
fn normalize(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (k, x) in map.iter_mut() {
                if k == "generatedAt" {
                    *x = json!("(not compared)");
                } else {
                    normalize(x);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        _ => {}
    }
}

fn outcome(result: Result<Value, RpcError>) -> Value {
    match result {
        Ok(mut value) => {
            normalize(&mut value);
            json!({"Success": value})
        }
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

/// Every repository's refs and HEAD, after the calls.
fn refs_of(base: &Path) -> anyhow::Result<Vec<String>> {
    let mut out = vec![];
    let mut names: Vec<_> = std::fs::read_dir(base)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        let dir = base.join(&name);
        let refs = git_out(&dir, &["for-each-ref", "--format=%(refname) %(objectname)"])?;
        let head = git_out(&dir, &["rev-parse", "--symbolic-full-name", "HEAD"])?;
        let worktrees = git_out(&dir, &["worktree", "list", "--porcelain"])?;
        out.push(format!("{name}: HEAD {head}{refs}{worktrees}"));
    }
    Ok(out)
}

fn reset_home(home: &Path) -> anyhow::Result<()> {
    let userdata = home.join("userdata");
    std::fs::create_dir_all(&userdata)?;
    for name in ["state.sqlite", "state.sqlite-wal", "state.sqlite-shm"] {
        let p = userdata.join(name);
        if p.exists() {
            std::fs::remove_file(p)?;
        }
    }
    Ok(())
}

async fn connect(sidecar: &Sidecar) -> anyhow::Result<RpcSession> {
    let http = EnvironmentHttp::new(sidecar.http_base_url());
    let token = http
        .exchange_bootstrap_token(&sidecar.bootstrap_token)
        .await?;
    let ticket = http.websocket_ticket(&token.access_token).await?;
    Ok(RpcSession::connect(&http.ws_url(&ticket)).await?)
}

fn start(binary: &str, entry: &Path, home: &Path) -> anyhow::Result<Sidecar> {
    let config = SidecarConfig {
        node_binary: binary.to_string(),
        server_entry: entry.to_path_buf(),
        t3_home: home.to_path_buf(),
        fixed_port: None,
    };
    let mut sidecar = Sidecar::spawn(&config)?;
    sidecar.wait_ready(Duration::from_secs(90))?;
    Ok(sidecar)
}

async fn run_calls(session: &RpcSession, base: &Path) -> Vec<Value> {
    let mut out = vec![];
    for (tag, payload) in calls(base) {
        out.push(outcome(session.call(tag, payload).await));
    }
    out
}

/// The next chunk within `secs`, acknowledged.
async fn next_values(
    stream: &mut vitre_rpc::Subscription,
    secs: u64,
) -> anyhow::Result<Vec<Value>> {
    match tokio::time::timeout(Duration::from_secs(secs), stream.next()).await {
        Ok(Some(StreamEvent::Values(values))) => {
            stream.ack()?;
            Ok(values)
        }
        Ok(Some(StreamEvent::Completed(result))) => {
            anyhow::bail!("the stream ended: {}", outcome(result))
        }
        Ok(None) => anyhow::bail!("the stream's channel closed"),
        Err(_) => anyhow::bail!("no chunk within {secs} s"),
    }
}

/// Reads status events until one satisfies `done`; the status as last known, merged.
async fn wait_status(
    who: &str,
    stream: &mut vitre_rpc::Subscription,
    status: &mut Value,
    what: &str,
    done: impl Fn(&Value) -> bool,
) -> anyhow::Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !done(status) {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        anyhow::ensure!(
            !left.is_zero(),
            "{who}: {what} not seen within 20 s (last status {status})"
        );
        for event in next_values(stream, left.as_secs().max(1)).await? {
            match event["_tag"].as_str() {
                Some("snapshot") => {
                    status["local"] = event["local"].clone();
                    status["remote"] = event["remote"].clone();
                }
                Some("localUpdated") => status["local"] = event["local"].clone(),
                Some("remoteUpdated") => status["remote"] = event["remote"].clone(),
                other => anyhow::bail!("{who}: an unknown status event {other:?}"),
            }
        }
    }
    Ok(())
}

/// (b): the status stream of the `stack` clone, around a stacked commit and push.
async fn check_stream(who: &str, session: &RpcSession, base: &Path) -> anyhow::Result<Value> {
    let stack = base.join("stack");
    let cwd = stack.to_string_lossy().into_owned();
    let mut stream = session.subscribe("subscribeVcsStatus", json!({"cwd": cwd}))?;
    let first = next_values(&mut stream, 20).await?;
    let mut snapshot = first
        .first()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("{who}: an empty first chunk"))?;
    anyhow::ensure!(
        snapshot["_tag"] == "snapshot",
        "{who}: the first event is not a snapshot: {snapshot}"
    );
    let mut status = json!({"local": snapshot["local"], "remote": snapshot["remote"]});
    normalize(&mut snapshot);
    println!("[vcs-spike] (b) {who}: a snapshot first");

    write(&stack, "stacked.txt", b"made for the stacked action\n")?;
    session
        .call("vcs.refreshStatus", json!({"cwd": cwd}))
        .await?;
    wait_status(
        who,
        &mut stream,
        &mut status,
        "the working tree's change",
        |s| s["local"]["hasWorkingTreeChanges"] == true,
    )
    .await?;
    println!("[vcs-spike] (b) {who}: the change reached the subscriber after vcs.refreshStatus");

    let mut action = session.subscribe(
        "git.runStackedAction",
        json!({"actionId": format!("spike-{who}"), "cwd": cwd, "action": "commit_push",
               "commitMessage": "Stacked by the spike"}),
    )?;
    let mut progress = vec![];
    let end = loop {
        match tokio::time::timeout(Duration::from_secs(60), action.next()).await {
            Ok(Some(StreamEvent::Values(values))) => {
                for v in values {
                    progress.push(json!({"kind": v["kind"], "phase": v["phase"],
                        "result": v.get("result").map(|r| json!({
                            "commit": r["commit"]["status"], "push": r["push"]["status"],
                            "branch": r["branch"]["status"], "pr": r["pr"]["status"]}))}));
                }
                action.ack()?;
            }
            Ok(Some(StreamEvent::Completed(result))) => break outcome(result),
            other => anyhow::bail!("{who}: the stacked action did not end: {other:?}"),
        }
    };
    println!("[vcs-spike] (b) {who}: the stacked action ran: {progress:?}, {end}");
    let pushed = git_out(
        &base.join("remote.git"),
        &["branch", "--list", "stack-topic"],
    )?;
    anyhow::ensure!(
        pushed.contains("stack-topic"),
        "{who}: the stacked action did not push to the remote"
    );
    let subject = git_out(&stack, &["log", "-1", "--format=%s"])?;
    anyhow::ensure!(
        subject.trim() == "Stacked by the spike",
        "{who}: the last commit is {subject:?}"
    );

    wait_status(
        who,
        &mut stream,
        &mut status,
        "the clean, pushed branch",
        |s| {
            s["local"]["hasWorkingTreeChanges"] == false
                && s["remote"]["hasUpstream"] == true
                && s["remote"]["aheadCount"] == 0
        },
    )
    .await?;
    println!(
        "[vcs-spike] (b) {who}: the subscriber saw the branch committed and pushed ({})",
        status["remote"]
    );

    stream.interrupt()?;
    loop {
        match tokio::time::timeout(Duration::from_secs(5), stream.next()).await {
            Ok(Some(StreamEvent::Values(_))) => continue,
            Ok(Some(StreamEvent::Completed(Err(RpcError::Failed { cause }))))
                if cause
                    .iter()
                    .any(|c| matches!(c, CauseEncoded::Interrupt { .. })) =>
            {
                break;
            }
            other => anyhow::bail!(
                "{who}: Interrupt was not answered with an interrupted Exit: {other:?}"
            ),
        }
    }
    println!("[vcs-spike] (b) {who}: Interrupt ends the stream");
    Ok(json!({"snapshot": snapshot, "progress": progress, "end": end}))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let entry = PathBuf::from(
        std::env::var("T3_SERVER_ENTRY").unwrap_or_else(|_| "apps/server/dist/bin.mjs".into()),
    );
    anyhow::ensure!(entry.exists(), "server entry {entry:?} not found");
    let gateway = std::env::var("VITRE_GATEWAY")
        .unwrap_or_else(|_| "apps/server-uni/build/vitre-server".into());
    let node = std::env::var("VITRE_NODE").unwrap_or_else(|_| "node".into());
    let dump = std::env::var("VITRE_SPIKE_DUMP").is_ok_and(|v| v == "1");
    let home = std::env::var("VITRE_SPIKE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::temp_dir().join(format!("vitre-spike-vcs-{}", std::process::id()))
        });
    std::fs::create_dir_all(&home)?;
    let home = std::fs::canonicalize(&home)?;
    anyhow::ensure!(
        !Command::new("git")
            .args(["rev-parse", "--is-inside-work-tree"])
            .current_dir(&home)
            .output()?
            .status
            .success(),
        "{home:?} is in a git repository: set VITRE_SPIKE_HOME outside one"
    );
    // The server's worktrees folder, where a review may look.
    let base = home.join("worktrees");

    // (a) and (b), Node alone.
    reset_home(&home)?;
    seed(&base)?;
    let sidecar = start(&node, &entry, &home)?;
    let session = connect(&sidecar).await?;
    let from_node = run_calls(&session, &base).await;
    if dump {
        for ((tag, payload), v) in calls(&base).iter().zip(&from_node) {
            println!("{tag} {payload}\n  {v}");
        }
        sidecar.shutdown();
        return Ok(());
    }
    let node_refs = refs_of(&base)?;
    let node_stream = check_stream("Node", &session, &base).await?;
    drop(session);
    sidecar.shutdown();
    println!("[vcs-spike] Node alone answered {} calls", from_node.len());

    // The gateway, from the same home and the same repositories.
    let gateway = std::fs::canonicalize(&gateway)?;
    reset_home(&home)?;
    seed(&base)?;
    let sidecar = start(gateway.to_str().unwrap(), &entry, &home)?;
    let check = async {
        let session = connect(&sidecar).await?;
        let from_gateway = run_calls(&session, &base).await;
        let mut differences = 0;
        for (i, ((tag, payload), (a, b))) in calls(&base)
            .iter()
            .zip(from_node.iter().zip(&from_gateway))
            .enumerate()
        {
            if a != b {
                differences += 1;
                println!(
                    "[vcs-spike] call {i} ({tag} {payload}) differs:\n  node:    {a}\n  gateway: {b}"
                );
            }
        }
        let gateway_refs = refs_of(&base)?;
        for (a, b) in node_refs.iter().zip(&gateway_refs) {
            if a != b {
                differences += 1;
                println!("[vcs-spike] the repositories differ:\n  node:    {a}\n  gateway: {b}");
            }
        }
        anyhow::ensure!(
            differences == 0,
            "{differences} answers or repositories differ"
        );
        println!(
            "[vcs-spike] (a) the gateway answered all {} calls as Node did, and left the same {} repositories",
            from_gateway.len(),
            gateway_refs.len()
        );
        let gateway_stream = check_stream("gateway", &session, &base).await?;
        anyhow::ensure!(
            gateway_stream == node_stream,
            "the status stream and the stacked action differ:\n  node:    {node_stream}\n  gateway: {gateway_stream}"
        );
        println!("[vcs-spike] (b) the snapshot and the stacked action's progress are Node's");
        Ok::<(), anyhow::Error>(())
    }
    .await;
    sidecar.shutdown();
    if std::env::var("VITRE_SPIKE_HOME").is_err() {
        let _ = std::fs::remove_dir_all(&home);
    }
    check?;
    println!("[vcs-spike] PASS");
    Ok(())
}
