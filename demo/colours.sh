#!/bin/bash
# Syntax colouring: a file of each language (Rust, C, Python, JSON,
# Markdown), edits that change what follows them, a window that opens in
# the middle of a long block comment, and typing in a file of 30 MB. Prints
# the status line at each stop, the colours as text where a window opens
# inside the comment, and for the big file how long the frames took and
# how much text they read. Pictures go to screenshots/colours/.
#
#   cargo build --offline --release && demo/colours.sh
#
# Works in scratch/colours, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/colours
rm -rf $work
mkdir -p $work screenshots/colours
rm -f screenshots/colours/*.png

session() { # session FILE LINE TOP: a session with FILE open, the cursor on LINE, TOP the first line in view
    printf 'minicode session 1\ntree hidden 1 %s\ntab %s:1 %s:1 %s 1 %s\nactive 1\n' \
        "$PWD/$work" "$2" "$2" "$3" "$PWD/$1" > $work/state
}

echo "--- 1. A file of each language ---"
timeout 60 "$bin" demo/colours/plates.rs demo/colours/ring.c demo/colours/words.py \
    demo/colours/window.json demo/colours/not-quite.json demo/colours/guide.md \
    --script demo/colours/languages.script --size 860x780 --no-tree
echo "exit status $?"

echo
echo "--- 2. Edits that change what follows them ---"
cp demo/colours/plates.rs $work/plates.rs
timeout 60 "$bin" $work/plates.rs --script demo/colours/editing.script --size 860x780 --no-tree
echo "exit status $?"
cmp demo/colours/plates.rs $work/plates.rs && echo "plates.rs is as it was"

echo
echo "--- 3. A window that opens in the middle of a long block comment ---"
awk 'BEGIN {
    print "#include <stdio.h>\n\nstatic const int last = 4000;\n"
    print "/* The squares up to 4000, for reference. Nothing in here is code:"
    for (n = 1; n <= 4000; n++)
        printf " *   int square_%d = %d * %d;   // \"%d\" /* is not the end\n", n, n, n, n * n
    print " */\n\nint main(void)\n{\n    printf(\"%d\\n\", last * last);\n    return 0;\n}"
}' > $work/squares.c
session $work/squares.c 2000 1996
timeout 60 "$bin" --session $work/state --script demo/colours/long-comment.script \
    --size 860x232 --timing
echo "exit status $?"

echo
echo "--- 4. Typing in a file of 30 MB ---"
awk 'BEGIN {
    for (n = 0; n < 120000; n++) {
        printf "/// Adds up the numbers below `limit`, each multiplied by %d.\n", n
        printf "fn sum_%d(limit: u64) -> u64 {\n    let mut total = 0;\n", n
        printf "    for i in 0..limit {\n        total += i * %d; // not \"a string\"\n    }\n", n
        printf "    println!(\"sum %d: {total}\");\n    total\n}\n\n", n
    }
}' > $work/big.rs
ls -l $work/big.rs | awk '{ printf "big.rs: %.1f MB, ", $5 / 1e6 }'; wc -l < $work/big.rs | awk '{ print $1 " lines" }'
# Five lines typed a key at a time on the empty line 600,030, each key its
# own command, so that a frame is drawn after every one.
{
    echo "status 14 opened by the session"
    for line in 1 2 3 4 5; do
        text="let part_$line = sum_$line(1_000) + 0x$line; // \"typed\" by the script, line $line"
        for ((i = 0; i < ${#text}; i++)); do echo "type ${text:i:1}"; done
        echo "key enter"
    done
    echo "status 14 typed five lines, a key at a time"
    echo "screenshot screenshots/colours/14-typed-in-a-big-file.png"
    # Taken back again: five lines and five line breaks.
    echo "key ctrl+z 10"
    echo "status 14 undone"
} > $work/typing.script
session $work/big.rs 600030 600010
timeout 120 "$bin" --session $work/state --script $work/typing.script --timing
echo "exit status $?"

echo
echo "--- 5. The same file: a comment opened in the middle, then a jump to the end ---"
session $work/big.rs 600030 600010
timeout 120 "$bin" --session $work/state --script demo/colours/big-comment.script --timing
echo "exit status $?"

rm -rf $work
