#!/bin/bash
# Works on a copy of demo/sample.rs with the mouse and the clipboard: clicks,
# double and triple clicks, drags past every edge of the text, Shift+wheel,
# typing and pasting over selections, whole-line cut and copy, a paste of
# several lines. Prints the status line at each stop, saves a picture of the
# window in screenshots/mouse-and-clipboard/, then shows what the session
# changed in the file and checks that the result still compiles.
#
#   cargo build --offline --release && demo/mouse-and-clipboard.sh
#
# Works in scratch/mouse, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

work=scratch/mouse
rm -rf $work
mkdir -p $work/tmp screenshots/mouse-and-clipboard
rm -f screenshots/mouse-and-clipboard/*.png
cp demo/sample.rs $work/sample.rs

timeout 60 "${MINICODE:-target/release/minicode}" $work/sample.rs \
    --script demo/mouse-and-clipboard.script --size 801x424 --no-tree
echo "exit status $?"

echo
echo "What the session changed (diff demo/sample.rs, the saved copy):"
diff demo/sample.rs $work/sample.rs

echo
echo "The saved copy, compiled with its tests:"
TMPDIR=$PWD/$work/tmp rustc --edition 2021 --test -o $work/sample-tests $work/sample.rs \
    && timeout 60 $work/sample-tests | grep 'test result'

rm -rf $work
