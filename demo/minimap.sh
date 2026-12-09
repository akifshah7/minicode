#!/bin/bash
# The minimap: the whole file drawn small down the right edge of the text,
# with the part that is on screen marked. First in copies of demo/long.rs
# (719 lines, a row of pixels a line) and demo/sample.rs (two rows a
# line): the mark going with the view, a click in the minimap, the mark
# dragged, a line typed, two panes with a minimap each, the dark theme,
# and a window too narrow to have one. Then in a Rust file of 10,000 lines
# and in one of 30 MB, where lines share rows: a line typed a key at a
# time, lines added, and jumps through the file, with how long the frames
# took. Prints the minimap at each stop and saves ten pictures in
# screenshots/minimap/.
#
#   cargo build --offline --release && demo/minimap.sh
#
# Works in scratch/minimap, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin="${MINICODE:-target/release/minicode}"
work=scratch/minimap
rm -rf $work
mkdir -p $work screenshots/minimap
rm -f screenshots/minimap/*.png
cp demo/long.rs demo/sample.rs $work/

echo "--- 1. A file of 719 lines, and a short one ---"
timeout 60 "$bin" $work/long.rs $work/sample.rs \
    --script demo/minimap.script --size 1100x780
echo "exit status $?"

echo
echo "What was changed in long.rs:"
diff demo/long.rs $work/long.rs && echo "nothing"

# A Rust file of FUNCTIONS functions, ten lines each.
rust() {
    awk -v functions="$1" 'BEGIN {
        for (n = 0; n < functions; n++) {
            printf "/// Adds up the numbers below `limit`, each multiplied by %d.\n", n
            printf "fn sum_%d(limit: u64) -> u64 {\n    let mut total = 0;\n", n
            printf "    for i in 0..limit {\n        total += i * %d; // not \"a string\"\n    }\n", n
            printf "    println!(\"sum %d: {total}\");\n    total\n}\n\n", n
        }
    }'
}
# A moment of doing nothing first, as much as it takes to read the file
# through and to make the picture of it (a slice at each tick), so that
# what is timed is the keys.
idle() {
    for ((i = 0; i < 130; i++)); do echo "hold 1"; done
}
# A line typed a key at a time on the empty line 10, lines added below
# it, each key its own command so that a frame is drawn after each; then
# the end of the file, the middle by a click in the minimap, the wheel,
# and the lines taken back.
keys() {
    idle
    echo "minimap $1 as it is read"
    echo "key down 9"
    text='let part = sum_1(1_000) + 0x1; // "typed" by the script'
    for ((i = 0; i < ${#text}; i++)); do echo "type ${text:i:1}"; done
    echo "minimap $(($1 + 1)) a line typed on line 10"
    for ((i = 0; i < 20; i++)); do echo "key enter"; done
    echo "minimap $(($1 + 2)) Enter x20"
    echo "key ctrl+end"
    echo "minimap $(($1 + 3)) Ctrl+End"
    echo "click map:$2"
    echo "minimap $(($1 + 4)) a click on the row of line $2"
    echo "move pane:1"
    echo "wheel up 30"
    echo "minimap $(($1 + 5)) wheel up x30"
    [ -n "$3" ] && echo "screenshot $3"
    echo "key ctrl+z 30"
    idle
    echo "minimap $(($1 + 6)) Ctrl+Z x30"
}

echo
echo "--- 2. A file of 10,000 lines: 15 of them to a row of pixels ---"
rust 1000 > $work/middling.rs
ls -l $work/middling.rs | awk '{ printf "middling.rs: %.1f MB, ", $5 / 1e6 }'; wc -l < $work/middling.rs | awk '{ print $1 " lines" }'
keys 20 5000 > $work/keys.script
timeout 120 "$bin" $work/middling.rs --no-tree --script $work/keys.script --timing
echo "exit status $?"

echo
echo "--- 3. A file of 30 MB: 1,800 lines to a row of pixels ---"
rust 120000 > $work/big.rs
ls -l $work/big.rs | awk '{ printf "big.rs: %.1f MB, ", $5 / 1e6 }'; wc -l < $work/big.rs | awk '{ print $1 " lines" }'
keys 30 600000 screenshots/minimap/35-thirty-megabytes.png > $work/keys.script
timeout 120 "$bin" $work/big.rs --no-tree --script $work/keys.script --timing
echo "exit status $?"

rm -rf $work
