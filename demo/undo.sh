#!/bin/bash
# Works with undo and redo on a three-line shopping list: typing, a paste,
# Backspace and Delete, typing over a selection, a cut line and a save, then
# all of it taken back one step at a time and brought back again. Prints the
# text and the status line at each stop, saves pictures of four of them in
# screenshots/undo/, then shows what the session left on disk.
#
#   cargo build --offline --release && demo/undo.sh
#
# Works in scratch/undo, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

work=scratch/undo
rm -rf $work
mkdir -p $work screenshots/undo
rm -f screenshots/undo/*.png
printf 'Shopping\n- bread\n' > $work/list.txt

timeout 60 "${MINICODE:-target/release/minicode}" $work/list.txt \
    --script demo/undo.script --size 720x224 --no-tree
echo "exit status $?"

echo
echo "list.txt afterwards (the text of stop 07, saved again at the end):"
cat -A $work/list.txt
echo

rm -rf $work
