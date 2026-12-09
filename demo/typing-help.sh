#!/bin/bash
# Typing help, in a Rust file and in a Python file: brackets and quotes
# closed as they are typed and typed over, new lines indented, closing
# brackets that go back to where their block began, the bracket at the
# cursor and its partner, and Ctrl+/ for comments, each followed by one
# Ctrl+Z. Prints the text with the cursor at each stop, then the two files
# as they were left, and runs them. Pictures go to screenshots/typing-help/.
#
#   cargo build --offline --release && demo/typing-help.sh
#
# Works in scratch/typing-help, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/typing-help
rm -rf $work
mkdir -p $work screenshots/typing-help
rm -f screenshots/typing-help/*.png
cp demo/typing-help/tally.rs demo/typing-help/tally.py $work/

echo "--- 1. Rust ---"
timeout 60 "$bin" $work/tally.rs --script demo/typing-help/rust.script --size 860x328 --no-tree
echo "exit status $?"
echo
echo "What was typed into tally.rs:"
diff demo/typing-help/tally.rs $work/tally.rs | grep '^>'
echo "It compiles and runs:"
rustc --edition 2021 -o $work/tally $work/tally.rs && $work/tally

echo
echo "--- 2. Python ---"
timeout 60 "$bin" $work/tally.py --script demo/typing-help/python.script --size 860x328 --no-tree
echo "exit status $?"
echo
echo "What was typed into tally.py:"
diff demo/typing-help/tally.py $work/tally.py | grep '^>'
echo "It runs:"
python3 $work/tally.py

rm -rf $work
