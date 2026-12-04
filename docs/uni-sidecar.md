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

## Slice 3: workspace (done)

`projects.listEntries`, `projects.readFile`, `projects.writeFile`, `projects.mutateEntry`,
`projects.copyEntry`, `projects.searchEntries`, `projects.searchContent`,
`projects.subscribeWorkspaceChanges*`, `filesystem.browse`, `assets.createUrl`, and the
HTTP route `GET /api/assets/*` (`apps/server-uni/workspace/`, `apps/server-uni/assets/`).

Workspace roots and the paths inside them, reading and writing files with their revisions,
creating, renaming, deleting and copying entries, the file index with fuzzy search, content
search through the bundled `rg`, workspace change events, `filesystem.browse`, and signed asset
URLs with the project favicon resolver and the route that serves them.

- Std work done for it (uni-lang branch `vitre-std3`):
  - An experimental **`ignore`** module: git's ignore syntax (`ignore.rules`, verdicts with
    negation, anchoring, directory-only patterns and `**`), and `ignore.walk`, a tree walk
    that leaves out what `.gitignore` (in each directory, above the root up to the
    repository's top, only inside a repository by default), `.ignore`, `.git/info/exclude`,
    the global excludes file and extra patterns leave out, and hidden names unless asked for;
    `ignore.repository_root`.
  - An experimental **`fuzzy`** module: `fuzzy.matcher`, Smith-Waterman with affine gaps whose
    scores are frizbee's value for value (fff's matcher; checked against `neo_frizbee` 0.10.2
    on 3,000 needle and path pairs with 0 to 6 typos), and `fuzzy.find`, which ranks a
    project's files and directories as fff's `mixedSearch` does: the query parser (words,
    `*.ext`, `!`, globs, `:line`), typos from the query's length, the file name, exact name,
    entry point, git status and path alignment bonuses, the directory scoring, the merge and
    its tie breaks.
  - `file.real_path` (realpath(3), a new runtime call) and `file.is_not_found` /
    `file.is_permission_denied` for errors of `file`, `fs` and `path`.
- Checked by `spike_workspace` in `apps/server-uni/scripts/integration.sh`: 110 calls made to
  Node alone and to the gateway from the same seeded workspaces (a git repository with ignored,
  changed and untracked files, and a plain folder outside any repository) give the same
  answers and leave the same files; the asset URLs Node signed are served by the gateway with
  the same status, type, `etag`, `last-modified` and bytes, and a page's stylesheet beside it,
  while hidden, escaping and tampered ones are 404; files written by hand reach a
  `projects.subscribeWorkspaceChanges` subscriber of either server, one chunk per Ack. The
  fuzzy ranking was also compared with fff's own on 52 queries over `apps/server/src` (about
  600 files): every score and every hit above the last score of a page is the same.

Decisions:

- **The gateway owns the workspace methods and the file index.** Node's index is no longer
  asked for anything; its `CheckpointReactor` still calls its own `WorkspaceEntries.refresh`
  after a turn, which is a no-op without an index. The gateway's index learns of changes from
  a recursive watch on the workspace instead (`workspace/watches.uni`, shared with the change
  streams, counted per root as Node's `WorkspaceWatcher` counts it): any change marks the
  index stale and the next request walks the workspace again, as fff's own watcher keeps
  fff's index current; a write through the gateway marks it stale at once, as Node's
  `refresh` does. An index is dropped after 15 idle minutes (`WORKSPACE_INDEX_IDLE_TTL`).
- **A thread's workspace is read from `state.sqlite`.** `assets.createUrl` for a workspace file
  names a thread; its workspace is the thread's worktree or its project's root. No RPC gives
  one thread's worktree (only the shell and thread streams, which carry everything), so the
  gateway runs the same queries as `getThreadShellById` and `getProjectShellById` on
  `projection_threads` and `projection_projects`, read only, in Node's database (WAL, so
  both may use it). Node still writes the projections until slice 6, which moves them here.
- **Asset URLs are interchangeable.** The gateway signs with the same `asset-access-signing-key`
  secret and the same claims, so a URL either server issued is served by the other, and the
  route answers with Effect's file-response headers (`etag`, `last-modified`,
  `content-type` as the `mime` package gives it).
- **Content search runs Node's `rg`.** The gateway finds `@vscode/ripgrep` from the server
  entry as Node's `import` does, and runs it with the same arguments, the same cap, window and
  20 s limit (`VITRE_GATEWAY_RG` overrides it).
- **The project favicon moved with the assets** (`ProjectFaviconResolver` and the `iconPath` of
  `t3.json`), since only `assets.createUrl` uses it.

What still differs from Node, and why:

- **Ties in search.** fff sorts with Rust's unstable sorts in two places (a partial sort when
  more than 100 files or folders match, and the merge of files and folders when more than 20
  are merged), so the order of hits with the same score there is fff's own accident; the
  gateway keeps them in path order. Scores, totals and the hits above the last score of a page
  agree.
- **fff's watcher.** fff updates its index from its own watcher; the gateway walks again. Where
  fff's watcher and walk disagree the answers differ: in a folder that is not a repository,
  files made after the first walk that the walk leaves out (hidden ones) enter fff's index
  anyway; a file a copy overwrote is sometimes lost from Node's index until the next walk; new
  files rank first among ties in fff. The spike keeps clear of these.
- **Git status** comes from `git status --porcelain` rather than libgit2; a rename in the work
  tree (which porcelain does not report) does not get fff's "changed" bonus.
- **Query constraints.** `type:` and `status:` words are dropped rather than applied, and globs
  are simpler than fff's (`*`, `**` and `?`).
- **The ignored-entries supplement** lists the folders it expands in sorted order, where Node's
  `readdir` gives the file system's order; it shows only in the order of supplement hits.
- **`localeCompare`** is exact for ASCII; other characters sort after letters by code point,
  where ICU folds accents.
- **Error causes** carry Node's system error text, made from the Uni error's reason
  (`ENOENT: no such file or directory, realpath '/x'`), exact for the common errors and close
  for the rest; a session without a method's scope is told so before its payload is checked,
  where Node checks the payload first.
- **Assets** are read whole into the response, not streamed, and have no range requests.

Left for later: fff's scan timeout (`WorkspaceSearchIndexScanTimedOut` after 15 s) is not
reproduced, and the watcher, like Node's, takes one inotify watch per folder of a workspace.

## Slice 4: VCS and git (done)

`subscribeVcsStatus*`, `vcs.refreshStatus`, `vcs.pull`, `vcs.listRefs`, `vcs.getFileBaseline`,
`vcs.getFileStatuses`, `vcs.createRef`, `vcs.switchRef`, `vcs.init`, `vcs.removeWorktree` and
`review.getDiffPreview` (`apps/server-uni/vcs/`). `git.runStackedAction*` stays in Node (see
the decisions below).

Git through the `git` binary as Node's `executeGit` runs it (status, refs, worktrees, pull,
init, baselines), the status broadcaster with its fetch interval, and diff previews.

- Std work done for it (uni-lang branch `slice4-std`):
  - Process groups: `cmd.new_process_group()` and `cmd.new_session()`, `child.kill_group()`,
    `child.signal_group(n)`, `child.is_group_alive()` and `child.terminate(grace_ms)`, which
    stops a leader with the rest of its group. Every git command the gateway runs is the leader
    of its own group, killed with its children (credential helpers, hooks, `ssh`) on a timeout.
  - An experimental **`diff`** module: `diff.patch(text)` and `diff.patches(text)` read what
    `git diff`, `git show`, `git format-patch` and `diff -u` write (files, modes, renames and
    copies with their similarity, object ids, binary files and `GIT binary patch` data, quoted
    names, hunks with their section, lines without a newline at the end) and `to_text()`
    writes it back as git does. Tested on real git output (`std_diff.uni`), and fuzzed
    (`compiler/fuzz/targets/diff.uni`): reading never fails, and a patch written and read again
    writes the same text. Computing a diff of two texts (U4) is not there yet; the types leave
    room for it. The gateway's check program reads every preview it makes back with it.
- Checked by `spike_vcs` in `apps/server-uni/scripts/integration.sh`: 100 calls made to Node
  alone and to the gateway, from the same seeded repositories (a clone with edits, a binary
  file, a staged rename, a deletion and untracked files; clean clones behind their remote; a
  detached HEAD; a branch that diverged; three linked worktrees; a repository with no commits;
  a plain folder and a missing one; the remote a bare repository on disk, every seeded commit
  made at the same time so that object ids agree) give the same answers, `generatedAt` aside,
  and leave the same refs, HEADs and worktrees: status, refs with their queries, kinds and
  pages, file statuses, baselines (text, binary, renamed, deleted, untracked, escaping), diff
  previews (with and without whitespace, against a branch, out of bounds), creating and
  switching refs, pulling (pulled, up to date, detached, diverged, no upstream), init (new,
  again, missing, `jj`, `unknown`) and removing worktrees (clean, dirty, forced), valid and
  invalid payloads. A `subscribeVcsStatus` subscriber of either server gets the same snapshot,
  then the working tree's change after `vcs.refreshStatus`; `git.runStackedAction`
  (`commit_push`, forwarded) commits and pushes to the bare remote with the same progress
  events, and the gateway's subscriber sees the clean, pushed branch through Node's refresh
  feed. Nothing reaches GitHub: the remote is a path, and a `gh` that fails is first on `PATH`.

Decisions:

- **The gateway owns the status broadcaster.** Its pollers, one per folder, refcounted by
  subscribers, fetch at `automaticGitFetchInterval` (0 is 30 s without a fetch) and back off
  after failures as Node's do; local and remote changes are published by fingerprint, and the
  1 s status caches, the 15 s (5 s after a failure) upstream fetch cache and the realpath keys
  are Node's. Node's own broadcaster is idle, since no app subscribes to it.
- **Node tells the gateway what it changes.** Node still changes repositories behind the
  gateway's back: the stacked action, worktrees made for threads, checkpoints. Its
  `VcsRefreshFeed` streams each refresh it would have done to `gateway.subscribeVcsRefreshRequests`,
  and the gateway refreshes that folder for its subscribers. After a change of its own, the
  gateway refreshes the folder forked, as Node does.
- **The PR comes from Node.** The remote status's change request is asked of Node
  (`gateway.vcsStatusPr`) with its source-control providers, their caches and the last PR
  known, when a remote names a provider; with none, Node's lookup can only fail and keep the
  PR it last knew, which is none.
- **`git.runStackedAction` stays in Node.** Most of it is not git: commit messages, branch
  names and PR titles and bodies come from text generation through the providers' small models,
  the PR is opened through the source-control providers (`gh`, `glab`, Azure, Bitbucket) with
  their change-request terms, and the completion toast is built from both. Those are slice 7's;
  moving only the git half would split one action, with one progress stream, across two
  processes. It moves with text generation and source control. Its refresh reaches the
  gateway's subscribers through the feed above.
- **Errors are Node's.** `GitCommandError`, `VcsProcessExitError` and the other tags carry the
  same fields, lengths in UTF-16 units, and a `cause` as `Schema.Defect` writes an error: its
  `name` and `message`.

What still differs from Node, and why:

- **`.t3code/vcs.json`** (a repository's choice of driver) is not read: every repository is
  git, which is the only driver Node registers.
- **No coalescing.** Node's caches share one read among callers that ask at once; the
  gateway's do not, so two callers at the same moment run git twice. The answers are the same.
- **Spawn failures.** A git that cannot start gives a `PlatformError` cause whose message is
  the Uni runtime's, not Effect's.
- **The last PR known** survives in Node when a repository's remotes stop naming a provider;
  the gateway then shows none.
- **Field order.** The gateway writes fields in their schema's order; the spike compares
  answers as JSON values, not bytes.

Left for later: `git.runStackedAction` (with slice 7), and `vcs.createWorktree`, which the app
never calls (slice 8).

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

| Gap                                                                                                        | Needed by |
| ---------------------------------------------------------------------------------------------------------- | --------- |
| File watching (FSEvents, inotify): done in slice 2 (`watch`)                                               | 2, 3      |
| Ignore rules and walking (`ignore`), a fuzzy matcher (`fuzzy`), `file.real_path`: done                     | 3         |
| PTY, and async reads of a raw file descriptor                                                              | 5         |
| Unified-diff parser (`diff`), child processes in a new process group or session: done in slice 4           | 4, 5, 6   |
| Computing a diff of two texts (U4; `diff` reads and writes patches only)                                   | 6         |
| Async functions taking views (`[str]`): they take `List<String>` today                                     | all       |
| An `if` expression as the value of a branch of another `if`; tuple patterns in `if const`                  | all       |
| A `Mutex` guard that lends its value (`lock()` copies it, so changes go through `mut self` methods)        | all       |
| Streaming HTTP bodies: byte responses on the server (assets are sent whole), response bodies on the client | 3, 6      |
| Generated contract types and decoders from `contracts.gen.json`                                            | 2 to 7    |
| Listing the environment                                                                                    | 2b        |
| The remote address of an HTTP request (sessions record the client's address)                               | auth      |
| Async code in `test` blocks (today: check programs under `apps/server-uni/checks`)                         | all       |
