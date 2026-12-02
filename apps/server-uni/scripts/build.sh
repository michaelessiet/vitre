#!/bin/sh
# Builds the Uni gateway as apps/server-uni/build/vitre-server (a release build).
#
#   UNI=/path/to/uni apps/server-uni/scripts/build.sh
#
# UNI is the Uni compiler, `uni` on PATH by default. It needs a compiler whose standard
# library has `http.listen(..., host)` and `Router.websocket_with_request` (see README.md).
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
uni=${UNI:-uni}
mkdir -p "$here/build"
"$uni" build "$here/main.uni" --release -o "$here/build/vitre-server"
