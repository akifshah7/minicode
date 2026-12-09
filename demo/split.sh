#!/bin/bash
# A window split into two panes with Ctrl+\: both show the file of the tab
# in front, each with its own cursor and its own place in the text. First
# in copies of demo/sample.rs and demo/notes.txt: the split, a place for
# each pane, typing in either, the wheel over the pane that does not have
# the keys, the find bar, undo from the other pane, a second tab, and the
# window made whole again. Then in a copy of demo/board.rs, where four
# lines are the same: what the right pane does among them and takes back
# with Ctrl+Z, and where that leaves the cursor of the left pane. Then in
# a Rust file of 30 MB, with one pane at its start and the other at its
# end, a line typed into each and a comment opened at the start, with how
# long the frames took. Prints the panes at each stop, saves nine pictures
# in screenshots/split/, and shows what was changed in the files.
#
#   cargo build --offline --release && demo/split.sh
#
# Works in scratch/split, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin="${MINICODE:-target/release/minicode}"
work=scratch/split
rm -rf $work
mkdir -p $work screenshots/split
rm -f screenshots/split/*.png
cp demo/sample.rs $work/sample.rs
cp demo/notes.txt $work/notes.txt

echo "--- 1. Two panes on a small file ---"
timeout 60 "$bin" $work/sample.rs $work/notes.txt \
    --script demo/split.script --size 1200x380
echo "exit status $?"

echo
echo "What was changed in sample.rs:"
diff demo/sample.rs $work/sample.rs

echo
echo "--- 2. Undo in one pane, and the cursor of the other ---"
cp demo/board.rs $work/board.rs
timeout 60 "$bin" $work/board.rs --no-tree \
    --script demo/split-undo.script --size 1000x380
echo "exit status $?"

echo
echo "What was changed in board.rs:"
diff demo/board.rs $work/board.rs && echo "nothing"

echo
echo "--- 3. A file of 30 MB: one pane at its start, the other at its end ---"
awk 'BEGIN {
    for (n = 0; n < 120000; n++) {
        printf "/// Adds up the numbers below `limit`, each multiplied by %d.\n", n
        printf "fn sum_%d(limit: u64) -> u64 {\n    let mut total = 0;\n", n
        printf "    for i in 0..limit {\n        total += i * %d; // not \"a string\"\n    }\n", n
        printf "    println!(\"sum %d: {total}\");\n    total\n}\n\n", n
    }
}' > $work/big.rs
ls -l $work/big.rs | awk '{ printf "big.rs: %.1f MB, ", $5 / 1e6 }'; wc -l < $work/big.rs | awk '{ print $1 " lines" }'
# A moment of doing nothing first, as much as it takes to read the file
# through in the background (a slice at each tick), so that the jump to
# its end is not what is measured.
idle() {
    for ((i = 0; i < 130; i++)); do echo "hold 1"; done
}
# A line typed a key at a time on the empty line 10, in the right pane, and
# one at the end, in the left pane: every key its own command, so that a
# frame with both panes is drawn after each.
{
    idle
    echo "key ctrl+end"
    echo "key ctrl+\\"
    echo "key ctrl+home"
    echo "key down 9"
    echo "panes 40 Ctrl+End, Ctrl+\\, Ctrl+Home, Down x9"
    text='let part = sum_1(1_000) + 0x1; // "typed" by the script'
    for ((i = 0; i < ${#text}; i++)); do echo "type ${text:i:1}"; done
    echo "key enter"
    echo "panes 41 a line typed at the start"
    echo "key f6"
    for ((i = 0; i < ${#text}; i++)); do echo "type ${text:i:1}"; done
    echo "panes 42 F6, a line typed at the end"
    echo "key ctrl+z 3"
    echo "panes 43 Ctrl+Z x3"
} > $work/typing.script
timeout 120 "$bin" $work/big.rs --no-tree --script $work/typing.script --timing
echo "exit status $?"

echo
echo "--- 4. The same file: a comment opened at the start, the end in the other pane ---"
# The end of the file is on show, and all of the file is to be read again
# for its colours: the frame after the key reads 2 MB of it and the ticks
# the rest, as after a jump to the end with one pane.
{
    idle
    echo "key ctrl+end"
    echo "key ctrl+\\"
    echo "key ctrl+home"
    echo "key down 9"
    echo "type /* "
    echo "panes 50 \"/* \" typed at the start"
    echo "key ctrl+z"
    echo "panes 51 Ctrl+Z"
} > $work/comment.script
timeout 120 "$bin" $work/big.rs --no-tree --script $work/comment.script --timing
echo "exit status $?"

rm -rf $work
