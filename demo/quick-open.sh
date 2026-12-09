#!/bin/bash
# The quick opener: Ctrl+P hangs a box below the tab bar, a few letters of
# a file's path typed into it list the files that have those letters in
# that order, best first, and Enter opens the one that is picked out, or
# goes to its tab. After a colon comes the number of a line, and Ctrl+G is
# the box with the colon in it: go to line. First in a small project made
# for the purpose; then in a folder of 20,000 files that also has a
# `target` and a `.git` with twice as many files in them, which the opener
# leaves out. Prints the opener at each stop, and for the big folder how
# long listing its files and looking through them for each letter took.
# Pictures go to screenshots/quick-open/.
#
#   cargo build --offline --release && demo/quick-open.sh
#
# Works in scratch/quick-open, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/quick-open
small=$work/project
big=$work/big
rm -rf $work
mkdir -p $small/docs $small/src/util $small/build $small/.git screenshots/quick-open
rm -f screenshots/quick-open/*.png

# The small project: nine files to open, and three things that git is
# told to leave alone or that are git's own.
printf 'A project made by demo/quick-open.sh.\n' > $small/README.md
printf 'all:\n\trustc src/sample.rs -o build/sample\n' > $small/Makefile
cp demo/notes.txt $small/docs/notes.txt
cp demo/colours/guide.md $small/docs/guide.md
cp demo/sample.rs $small/src/sample.rs
cp demo/typing-help/tally.rs $small/src/tally.rs
cp demo/colours/words.py $small/src/words.py
cp demo/colours/ring.c $small/src/util/ring.c
printf 'pub fn shout(text: &str) -> String {\n    text.to_uppercase()\n}\n' > $small/src/util/strings.rs
printf 'build/\n*.log\n' > $small/.gitignore
printf 'not a program\n' > $small/build/sample
printf 'started\n' > $small/sample.log
printf 'ref: refs/heads/main\n' > $small/.git/HEAD

echo "--- 1. A small project ---"
timeout 60 "$bin" $small/README.md --script demo/quick-open/small.script --size 1000x640
echo "exit status $?"

echo
echo "--- 2. A folder of 20,000 files, with a target and a .git beside them ---"
demo/quick-open/big-folder.sh $big
timeout 120 "$bin" $big/README.md --script demo/quick-open/big.script --timing
echo "exit status $?"

rm -rf $work
