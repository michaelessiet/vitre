#!/bin/sh
# Live integration test of the Uni gateway with the real Node server as its child.
#
# It starts the gateway as crates/vitre-sidecar starts the sidecar and checks:
#   (a) a method the gateway answers natively (server.probe);
#   (b) a method it forwards to Node (server.getTraceDiagnostics);
#   (c) a stream paced by Acks through it (orchestration.subscribeShell);
#   (d) Interrupt of that stream;
#   (e) SIGTERM to the gateway, or to its process group, takes everything down, and the
#       gateway exits when its Node child dies;
# then runs the app's own live spikes (spike_rpc, spike_typed, spike_client) against it, and
# slice 2's spike_config:
#   (f) settings, keybindings and getConfig answered by the gateway as Node answers them, from
#       the same files, leaving the same files;
#   (g) settings.json and keybindings.json edited by hand reach a subscribeServerConfig
#       subscriber, one chunk per Ack;
# and slice 3's spike_workspace:
#   (h) the workspace methods (projects.*, filesystem.browse, assets.createUrl) answered by the
#       gateway as Node answers them, from the same seeded workspaces, leaving the same files;
#   (i) asset URLs Node signed are served by the gateway over HTTP as Node serves them;
#   (j) files written by hand reach a projects.subscribeWorkspaceChanges subscriber, one chunk
#       per Ack;
# and slice 4's spike_vcs, with a `gh` that fails first on PATH so that nothing reaches GitHub:
#   (k) the VCS methods (vcs.*, review.getDiffPreview) answered by the gateway as Node answers
#       them, from the same seeded repositories, leaving the same refs;
#   (l) a subscribeVcsStatus subscriber gets a snapshot and the working tree's change, and sees
#       the commit and push of git.runStackedAction (forwarded) to a local bare remote.
#
# Needs: Node 24 on PATH, apps/server built (pnpm --filter t3 build:bundle), cargo, python3,
# and UNI pointing at a Uni compiler (see apps/server-uni/README.md).
#
#   UNI=/path/to/uni apps/server-uni/scripts/integration.sh
#
# SKIP_BUILD=1 reuses apps/server-uni/build/vitre-server. Logs go to .t3/gateway-integration.
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
gateway="$root/apps/server-uni/build/vitre-server"
entry="$root/apps/server/dist/bin.mjs"
scratch="$root/.t3/gateway-integration"

if [ ! -f "$entry" ]; then
    echo "apps/server is not built: run pnpm --filter t3 build:bundle" >&2
    exit 1
fi
if [ "${SKIP_BUILD:-0}" != 1 ]; then
    apps/server-uni/scripts/build.sh
fi
rm -rf "$scratch"
mkdir -p "$scratch"
export VITRE_GATEWAY_TRACE=1

run() {
    name=$1
    shift
    printf '%s ... ' "$name"
    if "$@" > "$scratch/$name.log" 2>&1; then
        echo ok
    else
        echo "FAILED (log: $scratch/$name.log)"
        tail -30 "$scratch/$name.log"
        exit 1
    fi
}

expect() {
    if grep -q "$2" "$scratch/$1.log"; then
        echo "  $3"
    else
        echo "  FAILED: $3 (no \"$2\" in $scratch/$1.log)"
        exit 1
    fi
}

# (a)-(d), with the gateway as a native sidecar binary (VITRE_SIDECAR_BINARY).
run spike_gateway env VITRE_SIDECAR_BINARY="$gateway" VITRE_SPIKE_HOME="$scratch/home-gateway" \
    cargo run -q -p vitre-rpc --example spike_gateway
expect spike_gateway '\[uni-gateway\] native server.probe' "(a) server.probe answered by the gateway"
expect spike_gateway '(a) native server.probe OK' "(a) the app got {} back"
expect spike_gateway '\[uni-gateway\] forward server.getTraceDiagnostics' "(b) server.getTraceDiagnostics forwarded to Node"
expect spike_gateway '(b) proxied server.getTraceDiagnostics OK' "(b) the app got Node's answer"
expect spike_gateway '\[uni-gateway\] native server.getConfig' "server.getConfig answered by the gateway"
expect spike_gateway '(c) subscribeShell with Ack pacing OK' "(c) the shell stream synchronized, one chunk per Ack"
expect spike_gateway '\[uni-gateway\] interrupt #' "(d) Interrupt passed on under Node's id"
expect spike_gateway '(d) Interrupt OK' "(d) the stream ended with an interrupted Exit"

# The app's spikes, with the gateway in Node's place and no change to the app: VITRE_NODE is
# the gateway, and the entry argument is a dummy (or the real entry, which it then runs).
echo dummy > "$scratch/dummy-entry"
run spike_rpc env VITRE_NODE="$gateway" T3_SERVER_ENTRY="$scratch/dummy-entry" \
    VITRE_GATEWAY_SERVER_ENTRY="$entry" VITRE_SPIKE_HOME="$scratch/home-rpc" \
    cargo run -q -p vitre-rpc --example spike_rpc
run spike_typed env VITRE_NODE="$gateway" T3_SERVER_ENTRY="$entry" \
    VITRE_SPIKE_HOME="$scratch/home-typed" cargo run -q -p vitre-rpc --example spike_typed
run spike_client env VITRE_NODE="$gateway" T3_SERVER_ENTRY="$entry" \
    VITRE_SPIKE_HOME="$scratch/home-client" cargo run -q -p vitre-client --example spike_client

# (f) and (g): slice 2, Node alone and then the gateway from the same files.
run spike_config env VITRE_GATEWAY="$gateway" VITRE_SPIKE_HOME="$scratch/home-config" \
    cargo run -q -p vitre-rpc --example spike_config
expect spike_config '\[uni-gateway\] native server.updateSettings' "(f) server.updateSettings answered by the gateway"
expect spike_config '(a) the gateway answered all' "(f) every answer and file the same as Node's"
expect spike_config 'an edit to settings.json by hand reached' "(g) settings.json edited by hand reached the subscriber"
expect spike_config 'one chunk per Ack' "(g) one chunk per Ack"
expect spike_config 'an edit to keybindings.json by hand reached' "(g) keybindings.json edited by hand reached the subscriber"

# (h)-(j): slice 3, Node alone and then the gateway from the same workspaces.
run spike_workspace env VITRE_GATEWAY="$gateway" VITRE_SPIKE_HOME="$scratch/home-workspace" \
    cargo run -q -p vitre-rpc --example spike_workspace
expect spike_workspace '\[uni-gateway\] native projects.searchEntries' "(h) projects.searchEntries answered by the gateway"
expect spike_workspace '\[uni-gateway\] native projects.subscribeWorkspaceChanges' "(h) the workspace change stream answered by the gateway"
expect spike_workspace '(a) the gateway answered all' "(h) every answer and workspace the same as Node's"
expect spike_workspace '(b) the gateway served the' "(i) Node's signed asset URLs served by the gateway"
expect spike_workspace 'gateway: a file written by hand reached' "(j) a file written by hand reached the subscriber"
expect spike_workspace 'gateway: one chunk per Ack' "(j) one chunk per Ack"

# (k) and (l): slice 4, Node alone and then the gateway from the same repositories, outside
# this repository (the spike's plain folder must not be in a git work tree).
mkdir -p "$scratch/stub-bin"
printf '#!/bin/sh\necho "gh is stubbed by the gateway integration test" >&2\nexit 1\n' > "$scratch/stub-bin/gh"
chmod +x "$scratch/stub-bin/gh"
vcs_home=$(mktemp -d "${TMPDIR:-/tmp}/vitre-spike-vcs.XXXXXX")
run spike_vcs env PATH="$scratch/stub-bin:$PATH" VITRE_GATEWAY="$gateway" VITRE_SPIKE_HOME="$vcs_home" \
    cargo run -q -p vitre-rpc --example spike_vcs
rm -rf "$vcs_home"
expect spike_vcs '\[uni-gateway\] native vcs.getFileBaseline' "(k) vcs.getFileBaseline answered by the gateway"
expect spike_vcs '\[uni-gateway\] native review.getDiffPreview' "(k) review.getDiffPreview answered by the gateway"
expect spike_vcs '\[uni-gateway\] native subscribeVcsStatus' "(l) the status stream answered by the gateway"
expect spike_vcs '\[uni-gateway\] forward git.runStackedAction' "(l) git.runStackedAction forwarded to Node"
expect spike_vcs '(a) the gateway answered all' "(k) every answer and repository the same as Node's"
expect spike_vcs 'gateway: the subscriber saw the branch committed and pushed' "(l) the stacked commit and push reached the subscriber"
expect spike_vcs "(b) the snapshot and the stacked action's progress are Node's" "(l) the snapshot and the progress the same as Node's"

# (e)
run shutdown python3 -I apps/server-uni/scripts/shutdown_check.py "$gateway" "$entry" "$scratch/shutdown"
grep '^\[shutdown\]' "$scratch/shutdown.log" | sed 's/^/  (e) /'

echo PASS
