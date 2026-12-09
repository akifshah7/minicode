#!/bin/bash
# Replace, and patterns, in the find bar: Ctrl+H and the second row,
# Enter to replace one hit and Ctrl+Alt+Enter to replace them all, each
# taken back by Ctrl+Z; "Regex" with groups, `$1` in what replaces a hit,
# and patterns that cannot be read. First in a file of 108 lines; then in
# one of 30 MB, where every hit of a word and of a pattern is replaced and
# taken back in one step; then a pattern that brings other engines to a
# halt, over one line of 5 MB of `a`. Prints the find bar and the status
# line at each stop, and for the big files how long the keys, the frames,
# the searches and the replacing took. Pictures go to screenshots/replace/.
#
#   cargo build --offline --release && demo/replace.sh
#
# Works in scratch/replace, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/replace
rm -rf $work
mkdir -p $work screenshots/replace
rm -f screenshots/replace/*.png

echo "--- 1. A file of 108 lines ---"
cp demo/sample.rs $work/sample.rs
timeout 60 "$bin" $work/sample.rs --script demo/replace/small.script --size 900x600 --no-tree
echo "exit status $?"
cmp demo/sample.rs $work/sample.rs && echo "sample.rs is as it was"

echo
echo "--- 2. The same file, saved after replacing ---"
timeout 60 "$bin" $work/sample.rs --script demo/replace/saved.script --size 900x600 --no-tree
echo "exit status $?"
sed -E 's/(\w+)\.count\b/count_of(\1)/g' demo/sample.rs | cmp - $work/sample.rs &&
    echo "sample.rs is what sed makes of it: $(grep -c 'count_of(' $work/sample.rs) lines with count_of("
rm $work/sample.rs

echo
echo "--- 3. A file of 30 MB ---"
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
ask() { # ask TEXT: TEXT in place of what the bar looks for
    echo "click find:text"
    echo "key ctrl+a"
    echo "type $1"
}
{
    echo "status 60 opened at its top"
    # A word that is there 480,000 times, and one that is there 240,000
    # times: the first replaced with the second.
    echo "key ctrl+h"
    keys "sum"
    echo 'find 61 Ctrl+H and typed "sum"'
    ask "total"
    echo "key tab"
    keys "sum"
    echo 'find 62 "total", to be replaced with "sum"'
    echo "screenshot screenshots/replace/13-big-file-before.png"
    echo "key ctrl+alt+enter"
    echo "find 63 Ctrl+Alt+Enter"
    echo "status 63"
    echo "screenshot screenshots/replace/14-big-file-replaced.png"
    ask "sum"
    echo 'find 64 "sum" is there as often as both were'

    # One Ctrl+Z, from the bar, takes all of it back; Ctrl+Y does it again.
    echo "key ctrl+z"
    echo "find 65 Ctrl+Z"
    echo "status 65"
    ask "total"
    echo 'find 66 "total" again'
    echo "screenshot screenshots/replace/15-big-file-undone.png"
    echo "key ctrl+y"
    echo "find 67 Ctrl+Y"
    echo "status 67"
    echo "key ctrl+z"
    echo "find 68 Ctrl+Z"
    echo "status 68"
    echo "key ctrl+z"
    echo "status 69 Ctrl+Z once too often"

    # A pattern with two groups: every one of the 120,000 functions gets
    # another name, with its number, and another name for its argument,
    # with its type.
    echo "click find:regex"
    ask 'fn sum_(\d+)\(limit: (\w+)\)'
    echo 'find 70 a click on "Regex" and a pattern'
    echo "click find:replace"
    echo "key ctrl+a"
    echo 'type fn total_$1(most: $2)'
    echo "find 71 what replaces it"
    echo "key ctrl+alt+enter"
    echo "find 72 Ctrl+Alt+Enter"
    echo "status 72"
    echo "text 72"
    echo "screenshot screenshots/replace/16-big-file-groups-replaced.png"
    ask 'fn total_(\d+)\(most: u64\)'
    echo "find 73 the new names"
    echo "key ctrl+z"
    echo "status 74 Ctrl+Z"
    ask 'fn sum_(\d+)\(limit: (\w+)\)'
    echo "find 75 the pattern of before"

    # Every line made a comment: 1.2 million hits without any text.
    ask '^'
    echo "click find:replace"
    echo "key ctrl+a"
    echo 'type // '
    echo 'find 76 "^", to be replaced with "// "'
    echo "key ctrl+alt+enter"
    echo "status 77 Ctrl+Alt+Enter"
    echo "screenshot screenshots/replace/17-big-file-every-line-a-comment.png"
    echo "key ctrl+z"
    echo "status 78 Ctrl+Z"

    # Patterns that have no start to look for: every word, every line
    # that has a word in it, and what is nowhere.
    ask '\w+'
    echo 'find 79 "\w+"'
    ask '.*total.*'
    echo 'find 80 ".*total.*"'
    ask '(\w+)\s*=\s*zebra\b'
    echo 'find 81 "(\w+)\s*=\s*zebra\b"'
    echo "status 81"
    echo "key escape"
} > $work/big.script
timeout 300 "$bin" $work/big.rs --script $work/big.script --no-tree --timing
echo "exit status $?"
rm $work/big.rs

echo
echo "--- 4. One line of 5 MB of a ---"
awk 'BEGIN { for (n = 0; n < 50000; n++) printf "%s", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"; print "" }' > $work/long.txt
ls -l $work/long.txt | awk '{ printf "long.txt: %.1f MB, ", $5 / 1e6 }'; wc -l < $work/long.txt | awk '{ print $1 " line" }'
{
    echo "key ctrl+f"
    echo "key alt+r"
    # No `b` anywhere: an engine that tries one way after the other tries
    # every way of cutting the line into runs of `a`.
    keys '(a+)+b'
    echo 'find 90 Ctrl+F, Alt+R and typed "(a+)+b"'
    echo "status 90"
    echo "screenshot screenshots/replace/18-no-b-in-five-megabytes-of-a.png"
    ask '(a|aa)+b'
    echo 'find 91 "(a|aa)+b"'
    ask '(a*)*b'
    echo 'find 92 "(a*)*b"'
    ask '(x+x+)+y|a+b'
    echo 'find 93 "(x+x+)+y|a+b"'
    # With something to find: the whole line is one hit.
    ask '^(a+)+$'
    echo 'find 94 "^(a+)+$"'
    echo "status 94"
    echo "key escape"
} > $work/long.script
timeout 300 "$bin" $work/long.txt --script $work/long.script --no-tree --timing
echo "exit status $?"

rm -rf $work
