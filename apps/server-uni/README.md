# Vitre server gateway (Uni)

The start of the rewrite of Vitre's Node sidecar (`apps/server`) in
[Uni](https://github.com/michaelessiet/uni-lang). It is a **strangler gateway**: the app talks
to it exactly as it talks to the Node sidecar, it answers what has been rewritten, and it runs
the Node server as a child on a private port for everything else. Each slice of the rewrite
moves more methods into Uni while the app keeps working. The roadmap is
[docs/uni-sidecar.md](../../docs/uni-sidecar.md).

```
Vitre app ──HTTP + /ws──▶ vitre-server (Uni, 127.0.0.1:<app port>)
                            ├─ native: readiness, /oauth/token, /api/auth/websocket-ticket,
                            │          /ws (Effect-RPC envelopes, Ping), server.probe,
                            │          settings, keybindings, getConfig, subscribeServerConfig
                            │          (settings.json and keybindings.json, watched),
                            │          projects.*, filesystem.browse, assets.createUrl and
                            │          GET /api/assets/* (the workspace), vcs.*,
                            │          subscribeVcsStatus and review.getDiffPreview (git)
                            └─ forwards the rest ──HTTP + /ws──▶ node apps/server (127.0.0.1:<private port>)
```

## What it does today (slices 1 to 4)

- **Startup.** Reads the bootstrap envelope from standard input (`--bootstrap-fd 0`), makes
  the folders under the Vitre home, the signing secret (`userdata/secrets/server-signing-key.bin`)
  and the environment id exactly as Node would, starts the Node child with an envelope of its
  own, waits for its readiness line, then listens on the app's port and prints
  `VITRE_BACKEND_READY_V1` when `VITRE_READY_SIGNAL=1`.
- **HTTP.** `GET /.well-known/t3/environment` (the same descriptor JSON),
  `POST /oauth/token` for the desktop bootstrap token, and `POST /api/auth/websocket-ticket`
  for bearer tokens. Every other request, and any credential the gateway does not handle
  (pairing links, DPoP, cookies), is forwarded to Node unchanged.
- **Tokens.** Session tokens and WebSocket tickets are signed byte for byte as Node signs them
  (`auth/tokens.uni` tests against tokens Node made), and sessions are rows in Node's
  `auth_sessions` table in `userdata/state.sqlite`. A token either server issues is valid on
  the other.
- **`/ws`.** Ticket (or bearer) authentication before the upgrade, with Node's 401 bodies. Then
  the gateway is the app's Effect-RPC server: it answers `Ping` and the native methods
  (`rpc/native.uni`), and relays everything else over its own `/ws` connection to Node for the
  same session, renumbering request ids and passing `Ack`, `Interrupt` and `Eof` through.
  Forwarded frames are never re-encoded; only the id is rewritten in place.
- **Supervision.** SIGTERM or SIGINT stops the Node child (SIGTERM, then SIGKILL after 500 ms)
  and exits 0. If the Node child dies, the gateway exits 1 and the app's supervisor restarts
  both. The child stays in the gateway's process group, so the app's group SIGTERM reaches it.
- **Settings and keybindings (slice 2).** `server.getSettings`, `server.updateSettings`,
  `server.upsertKeybinding`, `server.removeKeybinding`, `server.getConfig` and the
  `subscribeServerConfig` stream are answered here, with the same JSON as Node
  (`config/settings.uni`, `config/keybindings.uni`): the schemas' defaults and checks, the
  deep merge with its whole-value keys, sparse pretty-printed files written atomically,
  provider secrets in `userdata/secrets`, the same error tags and defect messages. The
  gateway owns `userdata/settings.json` and `userdata/keybindings.json`: it is their only
  writer (`config/store.uni`), syncs the default keybindings before Node starts, and follows
  edits made by hand with Uni's `watch` module, telling every config stream. The Node child
  reads the same files and follows them through its own watcher.
- **What still comes from Node.** `server.getConfig` asks the Node child for its config over
  the connection's upstream socket, under an id of the gateway's own (`rpc/link.uni`), and
  puts the gateway's settings, keybindings and issues into it: the providers, editors,
  environment, auth and observability parts are Node's until their slices. The config stream
  likewise subscribes to Node's stream, acknowledging it, for provider statuses and plan
  limits, drops Node's own settings and keybindings events, and paces what it sends the app
  by the app's Acks.

- **The workspace (slice 3).** `projects.listEntries`, `projects.searchEntries`,
  `projects.readFile`, `projects.writeFile`, `projects.mutateEntry`, `projects.copyEntry`,
  `projects.searchContent`, the `projects.subscribeWorkspaceChanges` stream,
  `filesystem.browse` and `assets.createUrl` are answered here (`workspace/`, `assets/`), with
  the same JSON and errors as Node, and `GET /api/assets/<token>/<name>` serves the signed
  asset URLs with Node's headers. The file index walks a workspace as Node's fff index does
  (`.gitignore` and `.ignore` through Uni's `ignore` module, hidden files only in a git
  repository, git's status of each file, the entries git ignores from `git ls-files`) and
  ranks with Uni's `fuzzy` module, which scores as fff does; it is walked again after a change
  the shared watcher reports, or a write through the gateway. Content search runs the same
  `rg` Node runs (`@vscode/ripgrep`, found from the server entry, or `VITRE_GATEWAY_RG`). A
  workspace file's URL is resolved through its thread, read from the projection tables of
  `state.sqlite`; asset tokens are signed with the `asset-access-signing-key` secret both
  servers share.

- **Git (slice 4).** `vcs.refreshStatus`, `vcs.pull`, `vcs.listRefs`, `vcs.getFileBaseline`,
  `vcs.getFileStatuses`, `vcs.createRef`, `vcs.switchRef`, `vcs.init`, `vcs.removeWorktree`,
  `review.getDiffPreview` and the `subscribeVcsStatus` stream are answered here (`vcs/`), with
  the same JSON and errors as Node. Git runs as Node's `executeGit` runs it (30 s, a 1 MB cap,
  the truncation marker, `GIT_CEILING_DIRECTORIES` for the cloud workspaces), each command the
  leader of its own process group, killed with its children on a timeout. The gateway owns the
  status broadcaster: one poller per folder at `automaticGitFetchInterval`, Node's caches and
  backoff, events by fingerprint. Node tells it of the repositories it changes itself (the
  stacked action, thread worktrees, checkpoints) over `gateway.subscribeVcsRefreshRequests`,
  and answers the branch's PR over `gateway.vcsStatusPr`, from its source-control providers.
  `git.runStackedAction` stays in Node, with the text generation and source control it needs.

### Why the Node child gets its own token

The gateway gives Node a fresh random bootstrap token, never the app's. Only the gateway
accepts the app's credential, so nothing that finds Node's private port can use it, and the
child's token changes with every start. The gateway does not need Node's token to talk to it:
for each app connection it signs a WebSocket ticket for the app's own session (the two servers
share the signing key and the sessions table), so Node sees the real session connect, check its
scopes and disconnect.

## Layout

| Path                                  |                                                                |
| ------------------------------------- | -------------------------------------------------------------- |
| `main.uni`                            | Startup, the Node child's lifecycle, signals                   |
| `boot/bootstrap.uni`                  | The bootstrap envelope, the home folder and its derived paths  |
| `boot/secrets.uni`                    | The secret store (`userdata/secrets/<name>.bin`)               |
| `auth/tokens.uni`                     | Session and WebSocket token signing and verification           |
| `auth/sessions.uni`                   | The `auth_sessions` table                                      |
| `auth/service.uni`                    | The token exchange and credential checks (`EnvironmentAuth`)   |
| `auth/client.uni`, `auth/instant.uni` | Client metadata; `toISOString` time text                       |
| `web/routes.uni`                      | The router, native HTTP handlers, the `/ws` guard              |
| `web/environment.uni`                 | The environment descriptor                                     |
| `rpc/envelope.uni`                    | Effect-RPC envelopes: a scanner for top-level fields, encoders |
| `rpc/connection.uni`                  | One app connection: routing, the writer and the upstream pump  |
| `rpc/native.uni`                      | The native method table, each method's scope and its handler   |
| `rpc/link.uni`                        | One connection's shared parts; the gateway's requests to Node  |
| `config/settings.uni`                 | `ServerSettings`: decoding, patches, the file, secrets, errors |
| `config/keybindings.uni`              | Keybinding rules, shortcuts, conditions, defaults, the keymap  |
| `config/store.uni`                    | The two files: cache, atomic writes, watching, subscribers     |
| `config/issues.uni`                   | Effect Schema's messages; lenient JSON                         |
| `workspace/service.uni`               | The workspace methods: payloads, answers, the change stream    |
| `workspace/paths.uni`                 | Workspace roots and the paths inside them                      |
| `workspace/files.uni`                 | Reading, writing, creating, renaming, deleting and copying     |
| `workspace/index.uni`                 | The file index: walking, git status, listing and search        |
| `workspace/content.uni`               | Content search with ripgrep                                    |
| `workspace/browse.uni`                | `filesystem.browse`                                            |
| `workspace/watches.uni`               | One shared watcher per workspace root                          |
| `workspace/collate.uni`               | `localeCompare`'s order                                        |
| `workspace/payload.uni`               | Payload fields with Effect's messages                          |
| `workspace/node.uni`                  | Node's error causes and `path` functions                       |
| `assets/access.uni`                   | Signed asset URLs, the favicon resolver, the asset route       |
| `vcs/service.uni`                     | The VCS methods: payloads, routing, answers                    |
| `vcs/git.uni`                         | Running git as `executeGit` does; `GitCommandError`            |
| `vcs/status.uni`                      | Local and remote status, their caches, the upstream fetch      |
| `vcs/broadcaster.uni`                 | Status pollers, events, the stream, Node's refresh feed        |
| `vcs/refs.uni`                        | Refs, switch, create, pull, worktrees, init, baselines         |
| `vcs/review.uni`                      | `review.getDiffPreview`                                        |
| `proxy/child.uni`                     | Starting and stopping the Node child                           |
| `proxy/forward.uni`                   | Forwarding HTTP requests                                       |
| `proxy/routes.uni`                    | Request id mapping between the app and Node                    |
| `checks/`                             | Check programs for async code (Uni `test` blocks cannot await) |
| `scripts/`                            | Build, test and integration scripts                            |

A later slice adds a native method by adding its tag and scope to `rpc/native.uni` with a
handler; a native HTTP route goes in `web/routes.uni`.

## Building

You need a Uni compiler whose standard library has `http.listen(..., host)`,
`Router.websocket_with_request`, the `watch`, `ignore`, `fuzzy` and `diff` modules,
`file.real_path` and process groups (uni-lang branch `slice4-std`, which has `vitre-std3` and
the branches before it in it; build it with `cargo build --release` in `compiler/`).

```sh
UNI=/path/to/uni-lang/compiler/target/release/uni apps/server-uni/scripts/build.sh
# or from the repo root: UNI=... pnpm run build:server-uni
```

This writes `apps/server-uni/build/vitre-server`, a release build of about 2 MB.

## Running

The app starts it in place of Node in either of two ways:

```sh
# 1. No code change: the gateway as the "Node binary". The entry argument is ignored unless
#    it is a .mjs/.js file, which then becomes the Node child's entry.
VITRE_NODE=$PWD/apps/server-uni/build/vitre-server \
VITRE_SERVER_ENTRY=$PWD/apps/server/dist/bin.mjs vp run dev:vitre

# 2. As a native sidecar binary (crates/vitre-sidecar): `<binary> --bootstrap-fd 0`, with the
#    app's Node binary and server entry passed on as VITRE_GATEWAY_NODE and
#    VITRE_GATEWAY_SERVER_ENTRY.
VITRE_SIDECAR_BINARY=$PWD/apps/server-uni/build/vitre-server vp run dev:vitre
```

By hand:

```sh
echo '{"mode":"desktop","noBrowser":true,"port":4777,"t3Home":"/tmp/vitre-home","host":"127.0.0.1","desktopBootstrapToken":"0123abcd","tailscaleServeEnabled":false,"tailscaleServePort":443}' |
  VITRE_GATEWAY_SERVER_ENTRY=apps/server/dist/bin.mjs VITRE_READY_SIGNAL=1 \
  apps/server-uni/build/vitre-server --bootstrap-fd 0
```

| Variable                     |                                                               |
| ---------------------------- | ------------------------------------------------------------- |
| `VITRE_GATEWAY_SERVER_ENTRY` | The Node server for the child (`apps/server/dist/bin.mjs`)    |
| `VITRE_GATEWAY_NODE`         | The Node binary for the child; `node` on `PATH` by default    |
| `VITRE_READY_SIGNAL=1`       | Print the readiness line                                      |
| `VITRE_GATEWAY_TRACE=1`      | Log on stderr whether each RPC request is native or forwarded |
| `VITRE_GATEWAY_RG`           | The `rg` for content search; else `@vscode/ripgrep`'s         |
| `T3CODE_HOME`                | Overrides the envelope's `t3Home`, as for Node                |

## Testing

```sh
# Unit tests in every module, then the check programs.
UNI=... apps/server-uni/scripts/test.sh

# Live: the gateway with the real Node server as its child, started as vitre-sidecar starts
# the sidecar. Needs Node 24, `pnpm --filter t3 build:bundle`, cargo and python3.
UNI=... apps/server-uni/scripts/integration.sh
```

The integration script runs `cargo run -p vitre-rpc --example spike_gateway`, which asserts
(a) a native method, (b) a forwarded method, (c) a stream paced by Acks and (d) `Interrupt`
through the gateway, then the app's own spikes (`spike_rpc`, `spike_typed`, `spike_client`)
with the gateway in Node's place, then slice 2's `spike_config`: (f) the same settings,
keybindings and `getConfig` calls made to Node alone and then to the gateway from the same
files must give the same answers and leave the same files, and (g) settings.json and
keybindings.json edited by hand must reach a `subscribeServerConfig` subscriber, one chunk per
Ack; then slice 3's `spike_workspace`: (h) 110 workspace calls (listing, search, reading,
writing, creating, renaming, deleting, copying, content search, browsing, asset URLs; valid
and not) made to Node alone and then to the gateway, from the same seeded git repository and
plain folder, must give the same answers and leave the same files, (i) the asset URLs Node
signed must be served by the gateway with the same status, headers and bytes, and (j) files
written by hand must reach a `projects.subscribeWorkspaceChanges` subscriber, one chunk per
Ack, nothing from `node_modules`; then slice 4's `spike_vcs`, with a `gh` that fails first on
`PATH`: (k) 100 VCS calls (status, refs, file statuses, baselines, diff previews, creating and
switching refs, pull, init, worktree removal; valid and not) made to Node alone and then to
the gateway, from the same seeded repositories (dirty, binary, renamed, behind, detached,
diverged, linked worktrees, no commits, a plain folder; the remote a bare repository on disk),
must give the same answers and leave the same refs, and (l) a `subscribeVcsStatus`
subscriber must get the same snapshot, the working tree's change, and the commit and push that
`git.runStackedAction` (forwarded) makes to the bare remote; then (e) `scripts/shutdown_check.py`: SIGTERM to the gateway
alone, SIGTERM to its process group, and the Node child dying.

## Limits

- Browser sessions are the Node server's: its cookie name has the child's port in it, so a
  cookie set through the gateway does not authenticate. The desktop app uses bearer tokens.
- Forwarded HTTP bodies are held whole, in both directions.
- `VITE_DEV_SERVER_URL` dev servers (state under `dev/`) are not supported; the desktop app
  never starts one.
- A settings change reaches the Node child through its file watcher, about 100 ms after the
  gateway writes it; a forwarded request made in that time sees the old settings.
- Search results with the same score are ranked in fff's order where fff sorts stably; where
  it uses Rust's unstable sorts (more than 100 matches, or more than 20 files and folders
  merged) equal scores may come in another order. See docs/uni-sidecar.md, slice 3.
- The file index is walked again in full after any change in its workspace (fff updates its
  own in place), and asset files are served whole, not streamed.
- The VCS status reads are not coalesced: callers at the same moment each run git, where
  Node's caches share one read. `.t3code/vcs.json` is not read (every repository is git). See
  docs/uni-sidecar.md, slice 4.
- Defects and errors whose text Effect makes from its own objects are close but not
  identical: a patch that fails `normalize` carries `{ message }` as its cause where Node
  serializes the whole `SchemaError`, and a `keybindings.json` that is not JSON gets the Uni
  JSON reader's message.
