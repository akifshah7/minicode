#!/bin/bash
# Walks the cursor through demo/sample.rs with every movement key, printing
# the status line at each stop and saving a picture of the window in
# screenshots/cursor-walk/.
#
#   cargo build --offline --release && demo/cursor-walk.sh

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

mkdir -p screenshots/cursor-walk
rm -f screenshots/cursor-walk/*.png
timeout 60 "${MINICODE:-target/release/minicode}" demo/sample.rs \
    --script demo/cursor-walk.script --size 720x424 --no-tree
