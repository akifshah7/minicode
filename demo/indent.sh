#!/bin/bash
# Indenting, in a Python file that uses four spaces and in a C file that
# uses tabs: Tab and Backspace by the level, Tab and Shift+Tab on selected
# lines, and a quote or a bracket typed around what is selected, each
# followed by one Ctrl+Z. Prints the text with the cursor at each stop,
# then what was changed in the two files, and runs them. Pictures go to
# screenshots/indent/.
#
# A picture cannot tell a tab from spaces. In what is printed for the C
# file, every tab is shown as `--->`.
#
#   cargo build --offline --release && demo/indent.sh
#
# Works in scratch/indent, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/indent
rm -rf $work
mkdir -p $work screenshots/indent
rm -f screenshots/indent/*.png
cp demo/indent/shapes.py demo/indent/shapes.c $work/
tabs() { sed 's/\t/--->/g'; }

echo "--- 1. Python, four spaces ---"
timeout 60 "$bin" $work/shapes.py --script demo/indent/python.script --size 860x500 --no-tree
echo "exit status $?"
echo
echo "What was changed in shapes.py:"
diff demo/indent/shapes.py $work/shapes.py | grep '^[<>]'
echo "Tabs in it: $(grep -c "$(printf '\t')" $work/shapes.py)"
echo "It runs:"
python3 $work/shapes.py

echo
echo "--- 2. C, tabs ---"
timeout 60 "$bin" $work/shapes.c --script demo/indent/c.script --size 860x500 --no-tree | tabs
echo "exit status ${PIPESTATUS[0]}"
echo
echo "What was changed in shapes.c:"
diff demo/indent/shapes.c $work/shapes.c | grep '^[<>]' | tabs
echo "Lines in it that start with a space: $(grep -c '^ ' $work/shapes.c)"
echo "It compiles and runs:"
cc -Wall -o $work/shapes $work/shapes.c && $work/shapes

rm -rf $work
