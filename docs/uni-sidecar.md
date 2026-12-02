# Rewriting the sidecar in Uni

Vitre's backend is `apps/server`, a Node and Effect server of about 97,000 lines that the app
starts as a sidecar (`crates/vitre-sidecar`) and talks to over HTTP and an Effect-RPC WebSocket
(`/ws`). This document is the plan for rewriting it in [Uni](https://github.com/michaelessiet/uni-lang),
one slice at a time, without the app ever losing a feature.

## Approach: a strangler gateway

The Uni server, `apps/server-uni` (built as `vitre-server`), owns the app's port from the first
slice. It answers what has been rewritten and runs the Node server as a child on a private
port for the rest:

- **Same protocol.** The app starts it like the Node sidecar (bootstrap envelope on stdin,
  `VITRE_BACKEND_READY_V1`, SIGTERM) and speaks the same HTTP routes and Effect-RPC envelopes
  to it. `VITRE_SIDECAR_BINARY` selects it; Node stays the default until the last slice.
- **Shared state.** Both servers use the same Vitre home: the signing secret in
  `userdata/secrets`, `userdata/state.sqlite`, the environment id. A token either issues is
  valid on the other. The gateway makes these before the child starts, as Node would.
- **Method by method.** On `/ws` the gateway answers the methods in its native table
  (`apps/server-uni/rpc/native.uni`) and forwards every other request to Node under ids of
  its own, passing `Ack`, `Interrupt` and `Eof` through. Moving a method to Uni is adding it to
  that table; the app does not change. A native method that still needs data only Node has
  can ask Node over the same upstream connection, since the gateway numbers upstream requests.
- **Done** when nothing is forwarded: the gateway stops starting Node, and the Node path in
  `vitre-sidecar` and `apps/server` can go.

The method list below comes from `crates/vitre-contracts/contracts.gen.json` (104 methods; a
`*` marks a stream) and `packages/contracts/src/rpc.ts`. The app calls 91 of them; the other
13 are listed under slice 8.

Each slice ends the same way: its methods answer natively with the same JSON as Node (checked
against Node's own answers), focused Uni tests, `apps/server-uni/scripts/integration.sh` green,
and a native-app pass over the affected screens.

## Slice 1: shell and protocol (done)

The gateway itself: bootstrap, folders, the signing secret and environment id; readiness;
`GET /.well-known/t3/environment`; `POST /oauth/token` for the desktop bootstrap token;
`POST /api/auth/websocket-ticket` for bearer tokens; `/ws` with ticket authentication, the
Effect-RPC envelope (`Request`, `Ack`, `Interrupt`, `Ping`/`Pong`, `Eof`, `Defect`) and the
upstream proxy; HTTP forwarding for every other route; the Node child's lifecycle; and
`VITRE_SIDECAR_BINARY` in `vitre-sidecar`.

- Native: `server.probe` (an authenticated round trip; `server.getConfig` is not
  self-contained, it reads settings, keybindings and provider state).
- Std work done for it (uni-lang branch `vitre-std`): `http.listen(port, config, host)`,
  `Router.websocket_with_request`, and a compiler fix for `module.CONSTANT.method()`.

## Slice 2: settings and config (done)

`server.getConfig`, `server.getSettings`, `server.updateSettings`, `server.upsertKeybinding`,
`server.removeKeybinding`, `subscribeServerConfig*`.

`settings.json` and `keybindings.json` with their defaults, validation and atomic writes, and
the config stream, which pushes changes made by hand to either file
(`apps/server-uni/config/`).

- Std work done for it (uni-lang branch `vitre-std2`): an experimental **`watch`** module:
  recursive folder, single folder and single file watching, created, modified, removed and
  renamed events with paths, batches coalesced after a quiet period, `Rescan` when changes
  were lost, `receive` and `receive_blocking`, `close`. inotify on Linux, waited on by the
  event loop through an epoll descriptor; FSEvents on macOS, on a dispatch queue that hands
  records to the loop through a pipe.
- Checked by `spike_config` in `apps/server-uni/scripts/integration.sh`: the same calls made
  to Node alone and to the gateway, from the same files, give the same answers and leave the
  same files and secrets; edits by hand reach a subscriber, one chunk per Ack.

Decisions:

- **The gateway owns the two files.** Node writes them only from the methods that now run in
  the gateway, so the gateway is their only writer, with one lock over its cache and its
  writes. Node keeps its own copy, which follows the files through its own watcher (the
  gateway's writes are, to Node, edits by hand). The default keybindings are synced by the
  gateway before the Node child starts, so Node's own startup sync finds nothing to write.
  Provider secrets (`userdata/secrets/provider-env-*.bin`) are written by the gateway and read
  by both.
- **What `getConfig` still takes from Node.** Provider statuses, available editors, the
  environment and auth descriptors, `cwd` and observability come from Node's own
  `server.getConfig`, asked over the connection's upstream socket under an id of the
  gateway's (`rpc/link.uni`); the gateway puts its settings, keybindings and issues into that
  answer, in Node's key order. Moving the editors needs `shell.openInEditor` and the
  environment listing below; the providers move in slice 6.
- **The config stream** is the gateway's: it subscribes to Node's stream for provider
  statuses and plan limits (acknowledging each chunk at once and dropping Node's own settings
  and keybindings events), puts its own settings and keybindings into Node's snapshot, adds
  its store's changes, and paces the app by its Acks. An Interrupt goes on to Node, whose
  interrupted `Exit` ends the stream.
- **Error texts.** Payload defects carry Effect's messages for the checks the contracts use;
  a `normalize` failure's cause is `{ message }` where Node serializes the whole
  `SchemaError`, and the text for a `keybindings.json` that is not JSON is the Uni reader's.

Left for a later slice (2b): `shell.openInEditor` and the editors on this machine
(`availableEditors`), `server.getTraceDiagnostics`, `server.getProcessDiagnostics`,
`server.getProcessResourceHistory` and `server.signalProcess`. Std gaps for them: a way to
list every environment variable (`os.env` reads one by name), for the login-shell `PATH`
hydration Node does at startup; reading the process table (`ps`) is enough for the
diagnostics.

## Slice 3: workspace

`projects.listEntries`, `projects.readFile`, `projects.writeFile`, `projects.mutateEntry`,
`projects.copyEntry`, `projects.searchEntries`, `projects.searchContent`,
`projects.subscribeWorkspaceChanges*`, `filesystem.browse`, `assets.createUrl`, and the
HTTP routes `/api/assets/*`.

Projects and their roots, the filesystem tree, reading and writing files, content search
through the bundled `rg` (its JSON output), fuzzy file search, workspace change events, and
signed asset URLs.

Std gaps: ignore rules on top of `watch` (per workspace); a **fuzzy file
index** (Node uses `@ff-labs/fff-node`): a scorer in the fzf style and a walker that honours
`.gitignore`, since `path.walk` does not; streaming HTTP responses of bytes for large assets
(`http.stream` takes a channel of text, and forwarding holds bodies whole).

## Slice 4: VCS and git

`subscribeVcsStatus*`, `vcs.refreshStatus`, `vcs.pull`, `vcs.listRefs`, `vcs.getFileBaseline`,
`vcs.getFileStatuses`, `vcs.createRef`, `vcs.switchRef`, `vcs.init`, `vcs.removeWorktree`,
`git.runStackedAction*`, `review.getDiffPreview`.

Git through the `git` binary (status, refs, worktrees, pull, stacked commit-push-PR actions),
the status broadcaster with its fetch interval, and diff previews.

Std gaps: a **unified-diff parser** (Node uses `@pierre/diffs`), with hunks, renames and
binary files; process groups for long git commands that must be cancelled with their children
(`process` cannot start a child in a new group or session).

## Slice 5: terminals

`terminal.open`, `terminal.attach*`, `terminal.write`, `terminal.resize`, `terminal.close`,
`subscribeTerminalMetadata*`.

Shells in pseudo-terminals with scrollback, attach and replay, resizing, metadata (cwd,
running command) and terminal logs under `userdata/logs/terminals`.

Std gaps: **PTY** support: `forkpty`/`openpty`, `TIOCSWINSZ`, the child in its own session,
and reading the master side in the event loop. Uni can call `forkpty` through C interop, but
`process` has only pipes, and there is no way to wait on an arbitrary file descriptor without
blocking the loop; the runtime needs an async read for a raw descriptor, or a `pty` module.

## Slice 6: orchestration, the event store and providers

`orchestration.dispatchCommand`, `orchestration.subscribeShell*`,
`orchestration.subscribeThread*`, `orchestration.getTurnDiff`,
`orchestration.getFullThreadDiff`, `orchestration.searchMessages`,
`orchestration.getArchivedShellSnapshot`, `server.refreshProviders`, `server.updateProvider`,
`server.providerAuth*`, `server.getComposerCapabilities`, `claude.installBinary*`, and the HTTP
routes `/api/orchestration/shell`, `/api/orchestration/threads/:threadId`,
`/api/orchestration/snapshot` and `/api/orchestration/dispatch`.

The heart of the server: the SQLite event store and its 36 migrations, the projections, the
command reactors, checkpoints and turn diffs, and the provider sessions. Providers move one at
a time, each behind the same session interface, in this order: **Codex** (`codex app-server`,
JSON-RPC over stdio), then **ACP** agents (JSON-RPC over stdio), then **Claude** (the CLI's
stream-json), then **OpenCode** (an HTTP server with server-sent events). Until a provider moves,
its sessions stay in Node, so this slice is several releases.

Std gaps: generated types and decoders for the contracts. The contracts are Effect schemas;
`vitre-contracts-gen` already turns `contracts.gen.json` into Rust, and a Uni generator would
give the gateway typed payloads instead of hand-written ones. `json.Value` holds numbers as
`f64` and cannot keep integers above 2^53 or a number's text, so payloads that are relayed must
stay text (as the proxy does now). A streaming HTTP client (Uni's reads whole bodies) for
OpenCode's event stream. Process groups to stop a provider with its children.

## Slice 7 (optional)

- LSP: `lsp.didOpen`, `lsp.didChange`, `lsp.didClose`, `lsp.completion`,
  `lsp.resolveCompletion`, `lsp.signatureHelp`, `lsp.hover`, `lsp.definition`,
  `lsp.references`, `lsp.rename`, `lsp.codeActions`, `lsp.resolveCodeAction`,
  `lsp.semanticTokens`, `lsp.format`, `lsp.serverStatus`, `lsp.subscribeDiagnostics*`
  (language servers over stdio with `Content-Length` framing).
- Text generation (titles, commit messages and summaries through the providers' small models;
  no RPC of its own).
- Source control: `server.discoverSourceControl`, `sourceControl.lookupRepository`,
  `sourceControl.cloneRepository`, `sourceControl.publishRepository` (the `gh`, `glab`, Azure
  and Bitbucket CLIs and APIs).
- Preview and MCP: `preview.open`, `preview.navigate`, `preview.resize`, `preview.refresh`,
  `preview.close`, `preview.list`, `preview.reportStatus`, `previewAutomation.connect*`,
  `previewAutomation.respond`, `previewAutomation.focusHost`, `subscribePreviewEvents*`,
  `subscribeDiscoveredLocalServers*`, and the MCP server the providers use for preview
  automation.
- Graph: `graph.runtimeStatus`, `graph.installRuntime*`, `graph.status`, `graph.query`,
  `graph.explain`, `graph.subgraph`, `graph.path`, `graph.build`.

These can stay in Node behind the gateway for as long as needed; the gateway forwards them.

## Slice 8: not rewritten

- Web, pairing and remote access: browser-session cookies, pairing links and the
  `/api/auth/browser-session`, `/api/auth/pairing-token`, `/api/auth/pairing-links`,
  `/api/auth/clients` routes, DPoP-bound tokens, and the static web app.
- Tailscale Serve, telemetry, self-update, the CLI subcommands, and the Bun runtime paths.
- The 13 methods the app never calls: `claude.getBinaryStatus`, `git.preparePullRequestThread`,
  `git.resolvePullRequest`, `graph.snapshot`, `orchestration.replayEvents`, `server.probe`
  (native already, as the gateway's proof of the native path), `server.updateServer`,
  `subscribeAuthAccess*`, `subscribeServerLifecycle*`, `subscribeTerminalEvents*`,
  `terminal.clear`, `terminal.restart` and `vcs.createWorktree`.

Until the last slice the gateway forwards all of these to Node, so nothing breaks for clients
that use them.

## Std gaps at a glance

| Gap                                                                                | Needed by |
| ---------------------------------------------------------------------------------- | --------- |
| File watching (FSEvents, inotify): done in slice 2 (`watch`); ignore rules for 3   | 2, 3      |
| PTY, and async reads of a raw file descriptor                                      | 5         |
| Fuzzy file index; `.gitignore`-aware walking                                       | 3         |
| Unified-diff parser                                                                | 4, 6      |
| Child processes in a new process group or session                                  | 4, 5, 6   |
| Streaming HTTP bodies: byte responses on the server, response bodies on the client | 3, 6      |
| Generated contract types and decoders from `contracts.gen.json`                    | 2 to 7    |
| Listing the environment                                                            | 2b        |
| The remote address of an HTTP request (sessions record the client's address)       | auth      |
| Async code in `test` blocks (today: check programs under `apps/server-uni/checks`) | all       |
