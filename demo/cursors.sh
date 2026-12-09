#!/bin/bash
# Several cursors in a copy of demo/sample.rs: a second one by Ctrl+click,
# typing, Backspace, Enter and undo at both, selections added by a
# Ctrl+double-click and a Ctrl+drag, a cursor that is out of view, Esc
# back to one, Ctrl+D for the next place with what is selected, from a
# cursor in a word and from a word selected by hand, Ctrl+Alt+Down and Up
# for a cursor on the next line, lines cut at two cursors and pasted
# back, Alt+Down and Up for moving the lines of the cursors and
# Ctrl+Shift+D for copying them. Prints the lines in view and the status
# line at each stop, saves pictures of seven of them in
# screenshots/cursors/, then shows what was changed in the file.
#
#   cargo build --offline --release && demo/cursors.sh
#
# Works in scratch/cursors, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

work=scratch/cursors
rm -rf $work
mkdir -p $work screenshots/cursors
rm -f screenshots/cursors/*.png
cp demo/sample.rs $work/sample.rs

timeout 60 "${MINICODE:-target/release/minicode}" $work/sample.rs \
    --script demo/cursors.script --size 720x224 --no-tree
echo "exit status $?"

echo
echo "What was changed in sample.rs:"
diff demo/sample.rs $work/sample.rs

rm -rf $work
