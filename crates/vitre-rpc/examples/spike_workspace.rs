//! Live check for slice 3 of the Uni gateway (`apps/server-uni`): the workspace methods.
//!
//! (a) The same calls are made to the Node server alone and to the gateway (with Node as its
//!     child), from the same Vitre home and the same seeded workspaces (a git repository and a
//!     plain folder, every file with the same modification time): `projects.listEntries`,
//!     `projects.searchEntries`, `projects.readFile`, `projects.writeFile`,
//!     `projects.mutateEntry`, `projects.copyEntry`, `projects.searchContent`,
//!     `filesystem.browse` and `assets.createUrl`, valid and not. Every answer must be the same,
//!     asset URLs compared by their claims without the expiry; the workspaces must end the same.
//! (b) The asset URLs Node signed are fetched over HTTP from Node and, in the second run, from
//!     the gateway: the same status, type, caching headers and bytes. URLs the gateway signs are
//!     served, a page's stylesheet beside it too, and tampered or escaping ones are not.
//! (c) A `projects.subscribeWorkspaceChanges` subscriber, of Node and of the gateway, gets
//!     files written by hand, one chunk per Ack, nothing from `node_modules`, and ends on
//!     Interrupt; a missing workspace fails as Node fails.
//!
//! Run from the repo root, after building the gateway and `apps/server`:
//!   VITRE_GATEWAY=apps/server-uni/build/vitre-server cargo run -p vitre-rpc --example spike_workspace
//! Env: T3_SERVER_ENTRY, VITRE_NODE (Node for the direct run, `node` by default),
//! VITRE_SPIKE_HOME.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use vitre_rpc::envelope::CauseEncoded;
use vitre_rpc::{EnvironmentHttp, RpcError, RpcSession, StreamEvent};
use vitre_sidecar::{Sidecar, SidecarConfig};

const PROJECT_ID: &str = "spike-workspace-project";
const THREAD_ID: &str = "spike-workspace-thread";
const ATTACHMENT_ID: &str = "spike-thread-0f8fad5b-d9cb-469f-a165-70867728950e";
/// 2026-01-01T00:00:00Z: every seeded file's modification time.
const SEEDED_AT: u64 = 1_767_225_600;

fn write(root: &Path, rel: &str, contents: &[u8]) -> anyhow::Result<()> {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(&p, contents)?;
    Ok(())
}

fn git(dir: &Path, args: &[&str]) -> anyhow::Result<()> {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "spike")
        .env("GIT_AUTHOR_EMAIL", "spike@example.invalid")
        .env("GIT_COMMITTER_NAME", "spike")
        .env("GIT_COMMITTER_EMAIL", "spike@example.invalid")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()?;
    anyhow::ensure!(status.success(), "git {args:?} failed");
    Ok(())
}

/// Sets every file's modification time below `dir` (not `.git`) to `SEEDED_AT`.
fn settle_times(dir: &Path) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        let ty = entry.file_type()?;
        if entry.file_name() == ".git" {
            continue;
        }
        if ty.is_dir() {
            settle_times(&p)?;
        } else if ty.is_file() {
            let f = std::fs::File::options().write(true).open(&p)?;
            f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(SEEDED_AT))?;
        }
    }
    Ok(())
}

const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R', 0, 0, 0,
    1,
];

/// The two workspaces, made afresh.
fn seed(ws: &Path) -> anyhow::Result<(PathBuf, PathBuf)> {
    if ws.exists() {
        std::fs::remove_dir_all(ws)?;
    }
    let repo = ws.join("repo");
    let plain = ws.join("plain");
    std::fs::create_dir_all(&repo)?;
    std::fs::create_dir_all(&plain)?;

    write(
        &repo,
        ".gitignore",
        b"dist/\n*.log\n.env\nnode_modules/\ncoverage/\n",
    )?;
    write(&repo, "README.md", b"# Spike\n\nHello from the readme.\n")?;
    write(&repo, "package.json", b"{\"name\":\"spike\"}\n")?;
    write(
        &repo,
        "src/main.ts",
        b"export function main() {\n  return hello();\n}\n",
    )?;
    write(&repo, "src/index.ts", b"export * from \"./main\";\n")?;
    write(
        &repo,
        "src/components/Button.tsx",
        b"export const Button = () => \"hello button\";\n",
    )?;
    write(
        &repo,
        "src/components/button-group.tsx",
        b"export const ButtonGroup = 1;\n",
    )?;
    write(
        &repo,
        "src/utils/strings.ts",
        b"export function hello(): string {\n  return \"Hello, world\";\n}\n",
    )?;
    write(&repo, "src/utils/main_helper.ts", b"// main helper\n")?;
    write(&repo, "docs/guide.md", b"A guide. hello hello\n")?;
    write(&repo, "docs/page.html", b"<html><head><link rel=\"stylesheet\" href=\"style.css\"></head><body>page</body></html>\n")?;
    write(&repo, "docs/style.css", b"body { color: red; }\n")?;
    write(&repo, "docs/.secret.css", b"hidden\n")?;
    write(&repo, "images/logo.png", PNG)?;
    write(
        &repo,
        "public/favicon.svg",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n",
    )?;
    write(
        &repo,
        "index.html",
        b"<link rel=\"icon\" href=\"/favicon.svg\">\n",
    )?;
    write(&repo, "empty.txt", b"")?;
    write(&repo, "bom.txt", b"\xef\xbb\xbfwith a bom\n")?;
    write(&repo, "big.txt", &vec![b'x'; 1_100_000])?;
    write(&repo, ".github/workflows/ci.yml", b"name: ci\n")?;
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "seed"])?;
    // Ignored, changed and untracked files, after the commit.
    write(&repo, "dist/bundle.js", b"bundle hello\n")?;
    write(&repo, "dist/assets/app.css", b"x\n")?;
    write(&repo, "app.log", b"log hello\n")?;
    write(&repo, ".env", b"SECRET=1\n")?;
    write(&repo, "node_modules/lib/index.js", b"module.exports = 1;\n")?;
    write(
        &repo,
        "src/utils/strings.ts",
        b"export function hello(): string {\n  return \"Hello, changed world\";\n}\n",
    )?;
    write(
        &repo,
        "src/new_feature.ts",
        b"export const feature = \"main\";\n",
    )?;
    std::os::unix::fs::symlink("/etc", repo.join("etc-link"))?;

    write(&plain, "notes.txt", b"plain notes, hello\n")?;
    write(&plain, ".hidden/secret.txt", b"secret\n")?;
    write(&plain, "node_modules/pkg/index.js", b"x\n")?;
    write(&plain, "src/app.py", b"print('hello')\n")?;
    write(&plain, "src/__pycache__/app.pyc", b"x")?;
    write(&plain, "art/icon.png", PNG)?;
    write(&plain, "art/photo.jpg", b"jpg")?;
    write(&plain, "data.bin", b"\x00\x01")?;
    write(&plain, ".ignore", b"*.tmp\n")?;
    write(&plain, "scratch.tmp", b"tmp\n")?;
    write(
        &plain,
        "t3.json",
        b"{ // project file\n \"iconPath\": \"art/icon.png\",\n}\n",
    )?;
    write(&plain, "Makefile", b"all:\n")?;
    settle_times(&repo)?;
    settle_times(&plain)?;
    Ok((repo, plain))
}

/// The state of a workspace after the calls: every path and its contents, `.git` left out.
fn tree(dir: &Path, prefix: &str, out: &mut Vec<(String, String)>) -> anyhow::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        let rel = format!("{prefix}{name}");
        let ty = e.file_type()?;
        if ty.is_dir() {
            out.push((rel.clone(), "<dir>".into()));
            tree(&e.path(), &format!("{rel}/"), out)?;
        } else if ty.is_symlink() {
            out.push((rel, "<link>".into()));
        } else {
            let bytes = std::fs::read(e.path())?;
            out.push((
                rel,
                format!("{} bytes {:x}", bytes.len(), simple_hash(&bytes)),
            ));
        }
    }
    Ok(())
}

fn simple_hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |h, x| {
        (h ^ *x as u64).wrapping_mul(0x100000001b3)
    })
}

fn calls(repo: &str, plain: &str, missing: &str) -> Vec<(&'static str, Value)> {
    let mut c: Vec<(&'static str, Value)> = vec![
        ("projects.listEntries", json!({"cwd": repo})),
        ("projects.listEntries", json!({"cwd": plain})),
        ("projects.listEntries", json!({"cwd": missing})),
        (
            "projects.listEntries",
            json!({"cwd": format!("{repo}/README.md")}),
        ),
        ("projects.listEntries", json!({})),
    ];
    for (q, limit) in [
        ("main", 20),
        ("main", 3),
        ("button", 10),
        ("btn", 10),
        ("str", 10),
        ("comp", 10),
        ("src/ut", 10),
        ("utils/strings.ts", 5),
        ("guide", 10),
        ("readme", 10),
        ("dist", 10),
        ("bundle", 10),
        ("@./src", 10),
        ("index", 10),
        ("feature", 10),
        ("xyzzy", 10),
        ("a", 200),
        ("main.ts:12", 10),
        ("*.ts", 10),
        ("ts !main", 10),
        ("Button", 10),
    ] {
        c.push((
            "projects.searchEntries",
            json!({"cwd": repo, "query": q, "limit": limit}),
        ));
    }
    for (q, limit) in [
        ("notes", 10),
        ("app", 10),
        ("icon", 10),
        ("secret", 10),
        ("make", 10),
    ] {
        c.push((
            "projects.searchEntries",
            json!({"cwd": plain, "query": q, "limit": limit}),
        ));
    }
    c.extend([
        ("projects.searchEntries", json!({"cwd": repo, "query": "  ", "limit": 10})),
        ("projects.searchEntries", json!({"cwd": repo, "query": "a", "limit": 0})),
        ("projects.searchEntries", json!({"cwd": repo, "query": "a", "limit": 201})),
        ("projects.searchEntries", json!({"cwd": missing, "query": "a", "limit": 5})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "src/main.ts"})),
        ("projects.readFile", json!({"cwd": format!(" {repo} "), "relativePath": " README.md "})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "bom.txt"})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "big.txt"})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "empty.txt"})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "images/logo.png"})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "src"})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "nope.txt"})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "../outside.txt"})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "/etc/hostname"})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "etc-link/hostname"})),
        ("projects.readFile", json!({"cwd": missing, "relativePath": "a.txt"})),
        ("projects.readFile", json!({"cwd": repo})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": ""})),
        ("projects.writeFile", json!({"cwd": repo, "relativePath": "src/written/new.ts", "contents": "export const written = \"main\";\n"})),
        ("projects.writeFile", json!({"cwd": repo, "relativePath": "README.md", "contents": "x", "baseRevision": "1:abc"})),
        ("projects.writeFile", json!({"cwd": repo, "relativePath": "gone.md", "contents": "x", "baseRevision": "1:abc"})),
        ("projects.writeFile", json!({"cwd": repo, "relativePath": "README.md/inside.txt", "contents": "x"})),
        ("projects.writeFile", json!({"cwd": repo, "relativePath": "../escape.txt", "contents": "x"})),
        ("projects.writeFile", json!({"cwd": repo, "relativePath": "spaces.txt", "contents": "  keeps its spaces  "})),
        ("projects.readFile", json!({"cwd": repo, "relativePath": "src/written/new.ts"})),
        ("projects.searchEntries", json!({"cwd": repo, "query": "written", "limit": 10})),
        ("projects.mutateEntry", json!({"_tag": "create", "cwd": repo, "relativePath": "made/file.txt", "kind": "file"})),
        ("projects.mutateEntry", json!({"_tag": "create", "cwd": repo, "relativePath": "made/dir", "kind": "directory"})),
        ("projects.mutateEntry", json!({"_tag": "create", "cwd": repo, "relativePath": "made/file.txt", "kind": "file"})),
        ("projects.mutateEntry", json!({"_tag": "create", "cwd": repo, "relativePath": "x", "kind": "socket"})),
        ("projects.mutateEntry", json!({"_tag": "rename", "cwd": repo, "fromRelativePath": "made/file.txt", "toRelativePath": "moved/file.txt"})),
        ("projects.mutateEntry", json!({"_tag": "rename", "cwd": repo, "fromRelativePath": "made/missing.txt", "toRelativePath": "moved/x.txt"})),
        ("projects.mutateEntry", json!({"_tag": "rename", "cwd": repo, "fromRelativePath": "README.md", "toRelativePath": "package.json"})),
        ("projects.mutateEntry", json!({"_tag": "delete", "cwd": repo, "relativePath": "made"})),
        ("projects.mutateEntry", json!({"_tag": "delete", "cwd": repo, "relativePath": "made"})),
        ("projects.mutateEntry", json!({"_tag": "delete", "cwd": repo, "relativePath": "../x"})),
        ("projects.mutateEntry", json!({"_tag": "explode", "cwd": repo})),
        ("projects.listEntries", json!({"cwd": repo})),
        ("projects.copyEntry", json!({"fromCwd": repo, "fromRelativePath": "docs", "toCwd": repo, "toRelativePath": "copied/docs"})),
        ("projects.copyEntry", json!({"fromCwd": repo, "fromRelativePath": "src/utils", "toCwd": plain, "toRelativePath": "copied/utils"})),
        ("projects.listEntries", json!({"cwd": repo})),
        ("projects.listEntries", json!({"cwd": plain})),
        ("projects.copyEntry", json!({"fromCwd": repo, "fromRelativePath": "README.md", "toCwd": plain, "toRelativePath": "notes.txt"})),
        // Not listed after this: Node's fff index sometimes loses a file that a copy overwrote.
        ("projects.copyEntry", json!({"fromCwd": repo, "fromRelativePath": "README.md", "toCwd": plain, "toRelativePath": "notes.txt", "overwrite": true})),
        ("projects.copyEntry", json!({"fromCwd": repo, "fromRelativePath": "nope", "toCwd": plain, "toRelativePath": "y"})),
        ("projects.searchContent", json!({"cwd": repo, "query": "hello"})),
        ("projects.searchContent", json!({"cwd": repo, "query": "Hello"})),
        ("projects.searchContent", json!({"cwd": repo, "query": "hello", "caseSensitive": true})),
        ("projects.searchContent", json!({"cwd": repo, "query": "fn|function \\w+", "regex": true})),
        ("projects.searchContent", json!({"cwd": repo, "query": "(", "regex": true})),
        ("projects.searchContent", json!({"cwd": repo, "query": "hello", "wholeWord": true, "includeGlob": "*.ts"})),
        ("projects.searchContent", json!({"cwd": repo, "query": "hello", "excludeGlob": "src/**"})),
        ("projects.searchContent", json!({"cwd": repo, "query": "hello", "includeGlob": "["})),
        ("projects.searchContent", json!({"cwd": repo, "query": "x", "maxResults": 1})),
        ("projects.searchContent", json!({"cwd": missing, "query": "x"})),
        ("projects.searchContent", json!({"cwd": repo, "query": ""})),
        ("filesystem.browse", json!({"partialPath": format!("{repo}/")})),
        ("filesystem.browse", json!({"partialPath": format!("{repo}/s")})),
        ("filesystem.browse", json!({"partialPath": format!("{repo}/.")})),
        ("filesystem.browse", json!({"partialPath": format!("{plain}/")})),
        ("filesystem.browse", json!({"partialPath": "./src", "cwd": repo})),
        ("filesystem.browse", json!({"partialPath": "../", "cwd": repo})),
        ("filesystem.browse", json!({"partialPath": "./src"})),
        ("filesystem.browse", json!({"partialPath": format!("{missing}/x")})),
        ("filesystem.browse", json!({"partialPath": "C:\\x"})),
        ("assets.createUrl", json!({"resource": {"_tag": "project-favicon", "cwd": repo}})),
        ("assets.createUrl", json!({"resource": {"_tag": "project-favicon", "cwd": plain}})),
        ("assets.createUrl", json!({"resource": {"_tag": "project-favicon", "cwd": format!("{repo}/src")}})),
        ("assets.createUrl", json!({"resource": {"_tag": "project-favicon", "cwd": missing}})),
        ("assets.createUrl", json!({"resource": {"_tag": "attachment", "attachmentId": ATTACHMENT_ID}})),
        ("assets.createUrl", json!({"resource": {"_tag": "attachment", "attachmentId": "nope"}})),
        ("assets.createUrl", json!({"resource": {"_tag": "workspace-file", "threadId": THREAD_ID, "path": "images/logo.png"}})),
        ("assets.createUrl", json!({"resource": {"_tag": "workspace-file", "threadId": THREAD_ID, "path": "docs/page.html"}})),
        ("assets.createUrl", json!({"resource": {"_tag": "workspace-file", "threadId": THREAD_ID, "path": format!("{repo}/index.html")}})),
        ("assets.createUrl", json!({"resource": {"_tag": "workspace-file", "threadId": THREAD_ID, "path": "src/main.ts"}})),
        ("assets.createUrl", json!({"resource": {"_tag": "workspace-file", "threadId": THREAD_ID, "path": "missing.png"}})),
        ("assets.createUrl", json!({"resource": {"_tag": "workspace-file", "threadId": THREAD_ID, "path": "../outside.png"}})),
        ("assets.createUrl", json!({"resource": {"_tag": "workspace-file", "threadId": "no-such-thread", "path": "a.png"}})),
        ("assets.createUrl", json!({"resource": {"_tag": "nothing"}})),
    ]);
    c
}

/// What a call gave, as JSON that can be compared: asset URLs by their claims, expiry left
/// out, and content search matches in order (ripgrep's order between files varies).
fn outcome(result: Result<Value, RpcError>) -> Value {
    match result {
        Ok(mut value) => {
            if let Some(url) = value.get("relativeUrl").and_then(Value::as_str) {
                value["relativeUrl"] = describe_url(url);
                value["expiresAt"] = json!("(not compared)");
            }
            // Which matches a capped search keeps depends on ripgrep's threads: only how many.
            let truncated = value_truncated(&value);
            if let Some(matches) = value.get_mut("matches").and_then(Value::as_array_mut) {
                if truncated == Some(true) {
                    let n = matches.len();
                    value["matches"] = json!(format!("{n} matches (not compared)"));
                    value["fileCount"] = json!("(not compared)");
                } else {
                    matches.sort_by_key(|m| m.to_string());
                }
            }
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

fn value_truncated(v: &Value) -> Option<bool> {
    v.get("truncated").and_then(Value::as_bool)
}

fn base64url_decode(s: &str) -> Vec<u8> {
    let mut out = vec![];
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => continue,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

/// An asset URL as its claims, without the expiry, and its file name.
fn describe_url(url: &str) -> Value {
    let rest = url.strip_prefix("/api/assets/").unwrap_or(url);
    let (token, name) = rest.split_once('/').unwrap_or((rest, ""));
    let payload = token.split('.').next().unwrap_or("");
    let mut claims: Value =
        serde_json::from_slice(&base64url_decode(payload)).unwrap_or(Value::Null);
    if claims.get("expiresAt").is_some() {
        claims["expiresAt"] = json!("(not compared)");
    }
    json!({"claims": claims, "name": name})
}

fn reset_home(home: &Path) -> anyhow::Result<()> {
    let userdata = home.join("userdata");
    std::fs::create_dir_all(userdata.join("attachments"))?;
    for name in ["state.sqlite", "state.sqlite-wal", "state.sqlite-shm"] {
        let p = userdata.join(name);
        if p.exists() {
            std::fs::remove_file(p)?;
        }
    }
    let attachment = userdata
        .join("attachments")
        .join(format!("{ATTACHMENT_ID}.png"));
    std::fs::write(&attachment, PNG)?;
    std::fs::File::options()
        .write(true)
        .open(&attachment)?
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(SEEDED_AT))?;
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

/// The project and the thread the workspace-file assets are named by.
async fn create_thread(session: &RpcSession, repo: &str) -> anyhow::Result<()> {
    let created_at = "2026-01-01T00:00:00.000Z";
    session
        .call(
            "orchestration.dispatchCommand",
            json!({"type": "project.create", "commandId": "spike-ws-cmd-project", "projectId": PROJECT_ID,
                   "title": "Workspace spike", "workspaceRoot": repo, "createdAt": created_at}),
        )
        .await?;
    session
        .call(
            "orchestration.dispatchCommand",
            json!({"type": "thread.create", "commandId": "spike-ws-cmd-thread", "threadId": THREAD_ID,
                   "projectId": PROJECT_ID, "title": "Workspace spike thread",
                   "modelSelection": {"instanceId": "codex", "model": "spike-model"},
                   "runtimeMode": "full-access", "branch": null, "worktreePath": null, "createdAt": created_at}),
        )
        .await?;
    // The projection is written after the command is accepted.
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}

async fn run_calls(
    session: &RpcSession,
    repo: &str,
    plain: &str,
    missing: &str,
) -> (Vec<Value>, Vec<String>) {
    let mut out = vec![];
    let mut urls = vec![];
    for (tag, payload) in calls(repo, plain, missing) {
        if tag == "spike.sleep" {
            tokio::time::sleep(Duration::from_millis(payload.as_u64().unwrap_or(0))).await;
            out.push(Value::Null);
            continue;
        }
        let result = session.call(tag, payload).await;
        if let Ok(v) = &result
            && let Some(url) = v.get("relativeUrl").and_then(Value::as_str)
        {
            urls.push(url.to_string());
        }
        out.push(outcome(result));
    }
    (out, urls)
}

/// An HTTP answer, as compared: status, the headers that matter, and the body.
async fn fetch(base: &str, url: &str) -> anyhow::Result<Value> {
    let response = reqwest::get(format!("{base}{url}")).await?;
    let status = response.status().as_u16();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let headers = json!({
        "content-type": header("content-type"),
        "cache-control": header("cache-control"),
        "x-content-type-options": header("x-content-type-options"),
        "etag": header("etag"),
        "last-modified": header("last-modified"),
        "content-length": header("content-length"),
    });
    let body = response.bytes().await?;
    Ok(
        json!({"status": status, "headers": if status == 200 { headers } else { Value::Null },
              "body": format!("{} bytes {:x}", body.len(), simple_hash(&body))}),
    )
}

/// The URLs fetched in (b), from one asset URL of each kind.
fn page_urls(urls: &[String]) -> Vec<String> {
    let mut out = urls.to_vec();
    for u in urls {
        if let Some(page) = u.strip_suffix("/page.html") {
            out.push(format!("{page}/style.css"));
            out.push(format!("{page}/.secret.css"));
            out.push(format!("{page}/..%2Fsrc%2Fmain.ts"));
            out.push(format!("{page}/missing.css"));
        }
        if let Some((token, name)) = u.rsplit_once('/') {
            out.push(format!("{token}x/{name}"));
        }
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
        Ok(Some(StreamEvent::Completed(result))) => anyhow::bail!("the stream ended: {result:?}"),
        Ok(None) => anyhow::bail!("the stream's channel closed"),
        Err(_) => anyhow::bail!("no chunk within {secs} s"),
    }
}

fn changed_paths(values: &[Value]) -> Vec<String> {
    values
        .iter()
        .flat_map(|v| v["paths"].as_array().cloned().unwrap_or_default())
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect()
}

/// Reads chunks, acknowledging each, until the paths seen hold all of `wanted`.
async fn wait_paths(
    stream: &mut vitre_rpc::Subscription,
    wanted: &[&str],
) -> anyhow::Result<Vec<String>> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut seen = vec![];
    while !wanted.iter().all(|w| seen.iter().any(|s: &String| s == w)) {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        anyhow::ensure!(
            !left.is_zero(),
            "{wanted:?} not seen within 15 s (saw {seen:?})"
        );
        let values = next_values(stream, left.as_secs().max(1)).await?;
        seen.extend(changed_paths(&values));
        stream.ack()?;
    }
    Ok(seen)
}

async fn check_stream(
    who: &str,
    session: &RpcSession,
    repo: &Path,
    missing: &str,
) -> anyhow::Result<Value> {
    let mut stream =
        session.subscribe("projects.subscribeWorkspaceChanges", json!({"cwd": repo}))?;
    tokio::time::sleep(Duration::from_millis(800)).await;
    write(repo, "src/live/first.ts", b"1\n")?;
    let seen = wait_paths(&mut stream, &["src/live/first.ts"]).await?;
    println!(
        "[workspace-spike] (c) {who}: a file written by hand reached the subscriber ({seen:?})"
    );

    // Not acknowledged: a second change waits for the Ack.
    write(repo, "src/live/second.ts", b"2\n")?;
    let values = next_values(&mut stream, 10).await?;
    let mut seen = changed_paths(&values);
    write(repo, "src/live/third.ts", b"3\n")?;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    anyhow::ensure!(
        stream.try_next().is_none(),
        "{who}: a chunk arrived before the previous one was acknowledged"
    );
    stream.ack()?;
    if !seen.iter().any(|p| p == "src/live/third.ts") {
        seen.extend(wait_paths(&mut stream, &["src/live/third.ts"]).await?);
    }
    anyhow::ensure!(
        seen.iter().any(|p| p == "src/live/second.ts"),
        "{who}: second.ts not seen: {seen:?}"
    );
    println!("[workspace-spike] (c) {who}: one chunk per Ack");

    write(repo, "node_modules/lib/changed.js", b"x\n")?;
    write(repo, "src/live/fourth.ts", b"4\n")?;
    let seen = wait_paths(&mut stream, &["src/live/fourth.ts"]).await?;
    anyhow::ensure!(
        !seen.iter().any(|p| p.contains("node_modules")),
        "{who}: node_modules reported: {seen:?}"
    );
    println!("[workspace-spike] (c) {who}: nothing from node_modules");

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
    println!("[workspace-spike] (c) {who}: Interrupt ends the stream");

    let mut failing = session.subscribe(
        "projects.subscribeWorkspaceChanges",
        json!({"cwd": missing}),
    )?;
    let ended = match tokio::time::timeout(Duration::from_secs(10), failing.next()).await {
        Ok(Some(StreamEvent::Completed(result))) => outcome(result),
        other => anyhow::bail!("{who}: a missing workspace did not fail: {other:?}"),
    };
    Ok(ended)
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
            std::env::temp_dir().join(format!("vitre-spike-workspace-{}", std::process::id()))
        });
    std::fs::create_dir_all(&home)?;
    let home = std::fs::canonicalize(&home)?;
    // Outside any git repository, so that the plain folder is walked as one.
    let ws = std::env::temp_dir().join(format!("vitre-spike-workspaces-{}", std::process::id()));
    let missing = ws.join("missing").to_string_lossy().into_owned();

    // (a) and (b), Node alone.
    reset_home(&home)?;
    let (repo, plain) = seed(&ws)?;
    let (repo_s, plain_s) = (
        repo.to_string_lossy().into_owned(),
        plain.to_string_lossy().into_owned(),
    );
    let sidecar = start(&node, &entry, &home)?;
    let session = connect(&sidecar).await?;
    create_thread(&session, &repo_s).await?;
    let (from_node, node_urls) = run_calls(&session, &repo_s, &plain_s, &missing).await;
    let fetch_urls = page_urls(&node_urls);
    let mut node_fetches = vec![];
    for u in &fetch_urls {
        node_fetches.push(fetch(&sidecar.http_base_url(), u).await?);
    }
    let mut node_tree = vec![];
    tree(&ws, "", &mut node_tree)?;
    let node_stream_end = check_stream("Node", &session, &repo, &missing).await?;
    drop(session);
    sidecar.shutdown();
    println!(
        "[workspace-spike] Node alone answered {} calls and served {} asset URLs",
        from_node.len(),
        node_fetches.len()
    );

    // The gateway, from the same home and the same workspaces.
    reset_home(&home)?;
    seed(&ws)?;
    let sidecar = start(gateway.to_str().unwrap(), &entry, &home)?;
    let outcome_check = async {
        let session = connect(&sidecar).await?;
        create_thread(&session, &repo_s).await?;
        let (from_gateway, gateway_urls) = run_calls(&session, &repo_s, &plain_s, &missing).await;
        let mut differences = 0;
        for (i, ((tag, payload), (a, b))) in calls(&repo_s, &plain_s, &missing).iter().zip(from_node.iter().zip(&from_gateway)).enumerate() {
            if a != b {
                differences += 1;
                println!("[workspace-spike] call {i} ({tag} {payload}) differs:\n  node:    {a}\n  gateway: {b}");
            }
        }
        let mut gateway_tree = vec![];
        tree(&ws, "", &mut gateway_tree)?;
        if node_tree != gateway_tree {
            differences += 1;
            for (a, b) in node_tree.iter().zip(&gateway_tree) {
                if a != b {
                    println!("[workspace-spike] the workspaces differ: node {a:?}, gateway {b:?}");
                }
            }
            println!("[workspace-spike] node left {} paths, the gateway {}", node_tree.len(), gateway_tree.len());
        }
        anyhow::ensure!(differences == 0, "{differences} answers or workspaces differ");
        println!("[workspace-spike] (a) the gateway answered all {} calls as Node did, and left the same {} paths", from_gateway.len(), gateway_tree.len());

        // (b) Node's URLs, from the gateway; then the gateway's own.
        let base = sidecar.http_base_url();
        let mut served = 0;
        for (u, want) in fetch_urls.iter().zip(&node_fetches) {
            let got = fetch(&base, u).await?;
            anyhow::ensure!(&got == want, "the asset {u} differs:\n  node:    {want}\n  gateway: {got}");
            if got["status"] == 200 {
                served += 1;
            }
        }
        anyhow::ensure!(served >= 5, "only {served} asset URLs were served");
        println!("[workspace-spike] (b) the gateway served the {} URLs Node signed as Node did ({served} files, the rest 404)", fetch_urls.len());
        for u in page_urls(&gateway_urls) {
            let got = fetch(&base, &u).await?;
            let i = fetch_urls.iter().position(|x| x.rsplit('/').next() == u.rsplit('/').next() && x.contains("x/") == u.contains("x/"));
            if let Some(i) = i {
                anyhow::ensure!(got["status"] == node_fetches[i]["status"], "the gateway's own URL {u} gave {got}");
            }
        }
        println!("[workspace-spike] (b) the gateway's own signed URLs fetched over HTTP");

        let gateway_stream_end = check_stream("gateway", &session, &repo, &missing).await?;
        anyhow::ensure!(gateway_stream_end == node_stream_end, "a missing workspace's stream ends differently:\n  node:    {node_stream_end}\n  gateway: {gateway_stream_end}");
        println!("[workspace-spike] (c) a missing workspace's stream fails as Node's does");
        Ok::<(), anyhow::Error>(())
    }
    .await;
    sidecar.shutdown();
    let _ = std::fs::remove_dir_all(&ws);
    outcome_check?;
    println!("[workspace-spike] PASS");
    Ok(())
}
