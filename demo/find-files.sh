#!/bin/bash
# Which files find in the whole folder looks in: what git ignores, `.git`
# itself and folders that are caches are left out, as the quick opener
# leaves them out, until "Ignored files" (Alt+I) takes them in; and the
# files box under the search box names the files that are read, as in
# `*.rs, !tests/`. A filter that cannot be read says why, and the one the
# folder was last searched with is there again at the next start. First
# in a small project made for the purpose; then in this repository, with
# its `target` and its `.git`; then in the folder of 20,000 files that
# demo/quick-open.sh works in, where `target` and `.git` hold 55,000
# more. Prints the panel at each stop, and for the last two how long
# each search took. Pictures go to screenshots/find-files/.
#
#   cargo build --offline --release && demo/find-files.sh
#
# Works in scratch/find-files, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/find-files
project=$work/project
big=$work/big
rm -rf $work
mkdir -p $project/docs $project/src $project/tests $project/build $project/.git \
    $project/target/debug screenshots/find-files
rm -f screenshots/find-files/*.png

# The project: sources, tests and notes, and beside them what git is told
# to leave alone, git's own folder, and a folder that cargo built into.
printf 'A project made by demo/find-files.sh.\n\nsample counts the words of a text; see docs/notes.txt.\n' > $project/README.md
cp demo/notes.txt $project/docs/notes.txt
cp demo/colours/guide.md $project/docs/guide.md
cp demo/sample.rs $project/src/sample.rs
cp demo/typing-help/tally.rs $project/src/tally.rs
cp demo/colours/words.py $project/src/words.py
printf '#[test]\nfn two_words_are_counted() {\n    assert_eq!(count("a word, a word").len(), 2);\n}\n' > $project/tests/counting.rs
printf 'build/\n*.log\n' > $project/.gitignore
printf 'the count of words: 12\n' > $project/build/report.txt
printf 'count started\ncount done\n' > $project/sample.log
printf 'ref: refs/heads/main\n' > $project/.git/HEAD
printf 'Count every word once\n' > $project/.git/COMMIT_EDITMSG
printf 'Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n' > $project/target/CACHEDIR.TAG
printf 'target/debug/sample: src/sample.rs\n\n# env-dep:COUNT_LIMIT\n' > $project/target/debug/sample.d

echo "--- 1. A small project ---"
timeout 60 "$bin" $project/README.md --script demo/find-files/small.script --size 1000x640 \
    --settings $work/settings
echo "exit status $?"
echo "the settings file:"
sed 's/^/    /' $work/settings

echo
echo "--- 2. The next start, with the same settings file ---"
timeout 60 "$bin" $project/README.md --script demo/find-files/next.script --size 1000x640 \
    --settings $work/settings
echo "exit status $?"

echo
echo "--- 3. This repository ---"
count() { find "$@" -type f | wc -l; }
echo "files in it: $(count .), of them $(count target) in target ($(du -sm target | cut -f1) MB)" \
    "and $(count .git) in .git ($(du -sm .git | cut -f1) MB)"
timeout 300 "$bin" README.md --script demo/find-files/repo.script --timing
echo "exit status $?"

echo
echo "--- 4. A folder of 20,000 files, with a target and a .git beside them ---"
demo/quick-open/big-folder.sh $big text
timeout 300 "$bin" $big/README.md --script demo/find-files/big.script --timing
echo "exit status $?"

rm -rf $work
