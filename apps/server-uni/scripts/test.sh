#!/bin/sh
# The gateway's own tests: every module's `test` blocks, then the check programs for the
# async parts (`checks/*.uni`, each exits 0 when it holds).
#
#   UNI=/path/to/uni apps/server-uni/scripts/test.sh
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
uni=${UNI:-uni}
cd "$here"
"$uni" test main.uni boot auth web rpc proxy config workspace assets vcs
for check in checks/*.uni; do
    "$uni" run "$check"
done
