#!/bin/bash
# Find in the current file: Ctrl+F and the find bar, every hit marked, the
# count ("3 of 17"), Enter and Shift+Enter through the hits, match case and
# whole word, text that is not there, and the text edited while the bar is
# open; first in a file of 108 lines, then in one of 30 MB, where every key
# is a command of its own so that a frame is drawn after each. Prints the
# find bar and the status line at each stop, and for the big file how long
# the keys, the frames and the search took. Pictures go to screenshots/find/.
#
#   cargo build --offline --release && demo/find.sh
#
# Works in scratch/find, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/find
rm -rf $work
mkdir -p $work screenshots/find
rm -f screenshots/find/*.png

echo "--- 1. A file of 108 lines ---"
cp demo/sample.rs $work/sample.rs
timeout 60 "$bin" $work/sample.rs --script demo/find/small.script --size 900x600 --no-tree
echo "exit status $?"
cmp demo/sample.rs $work/sample.rs && echo "sample.rs is as it was"

echo
echo "--- 2. A file of 30 MB ---"
awk 'BEGIN {
    for (n = 0; n < 120000; n++) {
        printf "/// Adds up the numbers below `limit`, each multiplied by %d.\n", n
        printf "fn sum_%d(limit: u64) -> u64 {\n    let mut total = 0;\n", n
        printf "    for i in 0..limit {\n        total += i * %d; // not \"a string\"\n    }\n", n
        printf "    println!(\"sum %d: {total}\");\n    total\n}\n\n", n
    }
}' > $work/big.rs
ls -l $work/big.rs | awk '{ printf "big.rs: %.1f MB, ", $5 / 1e6 }'; wc -l < $work/big.rs | awk '{ print $1 " lines" }'
keys() { # keys TEXT: TEXT typed a key at a time, each key a command of its own
    local text=$1 i
    for ((i = 0; i < ${#text}; i++)); do echo "type ${text:i:1}"; done
}
{
    echo "status 30 opened at its top"
    # The name of the last function in the file, 1.2 million lines down.
    # On the way there: "s", "su" and "sum" are in the file some hundred
    # thousand times each.
    echo "key ctrl+f"
    keys "sum_119999"
    echo 'find 31 Ctrl+F and typed "sum_119999"'
    echo "status 31"
    echo "screenshot screenshots/find/12-big-file-the-last-function.png"

    # A word that is there 480,000 times. From the end of the file, where
    # the cursor is now: on to the last hit, round to the first, and back.
    echo "key ctrl+a"
    keys "total"
    echo 'find 32 Ctrl+A and typed "total"'
    echo "status 32"
    echo "key enter 3"
    echo "find 33 Enter three times"
    echo "key enter"
    echo "find 34 Enter once more"
    echo "status 34"
    echo "screenshot screenshots/find/13-big-file-round-to-the-first.png"
    echo "key shift+enter"
    echo "find 35 Shift+Enter"
    echo "status 35"

    # Whole word: "sum" is half the time the start of a name.
    echo "key ctrl+a"
    keys "sum"
    echo 'find 36 Ctrl+A and typed "sum"'
    echo "status 36"
    echo "click find:word"
    echo 'find 37 a click on "Whole word"'
    echo "status 37"
    echo "screenshot screenshots/find/14-big-file-whole-word.png"
    echo "click find:word"

    # Text that is not there.
    echo "key ctrl+a"
    keys "zebra"
    echo 'find 38 Ctrl+A and typed "zebra"'
    echo "status 38"
    echo "screenshot screenshots/find/15-big-file-no-results.png"

    # The text edited with the bar open: one more hit at once, and one
    # fewer after the undo.
    echo "key ctrl+a"
    keys "total"
    echo 'find 39 Ctrl+A and typed "total"'
    echo "click 9:2"
    echo "key enter"
    keys "// in total"
    echo "find 40 a click at the end of line 9, Enter and a comment typed"
    echo "status 40"
    echo "screenshot screenshots/find/16-big-file-edited.png"
    echo "key ctrl+z 2"
    echo "find 41 Ctrl+Z twice"
    echo "status 41"
} > $work/big.script
timeout 120 "$bin" $work/big.rs --script $work/big.script --no-tree --timing
echo "exit status $?"

rm -rf $work
