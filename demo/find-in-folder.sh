#!/bin/bash
# Find in the whole folder: Ctrl+Shift+F opens a panel above the status
# line, Enter in its box searches every file under the folder of the file
# tree, and what is found is listed file by file, every line that has a hit
# with its number. Enter or a click on such a line opens the file in a tab,
# at the hit. First in a small project made for the purpose, with files
# that are left out (binary ones, one that may not be read, a folder that
# may not be read) and a link that leads round in a circle; then in a
# folder that also holds a file of 30 MB, where the window is typed into
# while the search goes on. Prints the panel at each stop, and for the big
# folder how long the searches and the frames drawn meanwhile took.
# Pictures go to screenshots/find-in-folder/.
#
#   cargo build --offline --release && demo/find-in-folder.sh
#
# Works in scratch/find-in-folder, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/find-in-folder
project=$work/project
chmod -R u+rwx $work 2>/dev/null
rm -rf $work
mkdir -p $project/docs $project/src/util $project/build $project/photos $project/private \
    screenshots/find-in-folder
rm -f screenshots/find-in-folder/*.png

# The project: text in three languages and two encodings, and around it
# what a search has to leave out or must not get lost in.
printf 'A project made by demo/find-in-folder.sh.\n\nsample counts the words of a text; see docs/notes.txt.\n' > $project/README.md
cp demo/notes.txt $project/docs/notes.txt
cp demo/colours/guide.md $project/docs/guide.md
printf 'Word count\r\n==========\r\n\r\nThe count is kept per word.\r\nNothing is counted twice.\r\n' > $project/docs/windows.txt
printf 'Le compte (count) des mots: caf\351, cr\350me, na\357f.\n' > $project/docs/latin1.txt
cp demo/sample.rs $project/src/sample.rs
cp demo/typing-help/tally.rs $project/src/tally.rs
cp demo/colours/words.py $project/src/words.py
cp demo/colours/ring.c $project/src/util/ring.c
printf 'pub fn shout(text: &str) -> String {\n    text.to_uppercase()\n}\n' > $project/src/util/strings.rs
printf 'all:\n\trustc src/sample.rs\n' > $project/Makefile
# Not text: a program and a picture, each with the word in it.
printf '\177ELF\002\001\001\000\000\000 count \000\000' > $project/build/sample
printf '\211PNG\r\n\032\n\000\000\000\rIHDR count' > $project/photos/count.png
# Not to be read: a file, and a folder with a file in it.
printf 'count me out\n' > $project/secret.txt
printf 'dear diary, I lost count\n' > $project/private/diary.txt
chmod 000 $project/secret.txt $project/private
# A link back up, which leads round and round, and one to a file.
ln -s .. $project/src/util/up
ln -s docs/notes.txt $project/notes-link.txt

echo "--- 1. A small project ---"
timeout 60 "$bin" $project/README.md --script demo/find-in-folder/small.script --size 1000x640
echo "exit status $?"


echo
echo "--- 2. The same project with a file of 30 MB in it ---"
awk 'BEGIN {
    for (n = 0; n < 120000; n++) {
        printf "/// Adds up the numbers below `limit`, each multiplied by %d.\n", n
        printf "fn sum_%d(limit: u64) -> u64 {\n    let mut total = 0;\n", n
        printf "    for i in 0..limit {\n        total += i * %d; // not \"a string\"\n    }\n", n
        printf "    println!(\"sum %d: {total}\");\n    total\n}\n\n", n
    }
}' > $project/src/big.rs
ls -l $project/src/big.rs | awk '{ printf "src/big.rs: %.1f MB, ", $5 / 1e6 }'; wc -l < $project/src/big.rs | awk '{ print $1 " lines" }'
ask() { # ask TEXT: TEXT in place of what the box asks for, and Enter
    echo "click results:text"
    echo "key ctrl+a"
    echo "type $1"
    echo "key enter"
}
{
    # A word that is in the big file 480,000 times, and in two others.
    echo "key ctrl+shift+f"
    echo "type total"
    echo "key enter"
    echo 'results 30 Ctrl+Shift+F, "total" and Enter'
    echo "screenshot screenshots/find-in-folder/09-big-folder.png"
    # The last of the thousand lines that are listed of the big file.
    echo "key down"
    echo "key pagedown 84"
    echo "results 31 Down, and Page Down 84 times"

    # A pattern with two groups, which is there 120,000 times; the start
    # of every line, 1.2 million times; and what is nowhere.
    echo "click results:regex"
    ask 'fn sum_(\d+)\(limit: (\w+)\)'
    echo 'results 32 a click on "Regex" and a pattern'
    ask '^'
    echo 'results 33 "^"'
    ask '(\w+)\s*=\s*zebra\b'
    echo 'results 34 "(\w+)\s*=\s*zebra\b"'

    # A pattern that has no start to look for, and takes a second or
    # more for 30 MB. This time the script does not wait: it clicks into
    # the text, types, and opens a tab while the search is going on.
    echo "folder go-on"
    ask '.*total.*'
    echo "click 3:1"
    echo "key end"
    echo "type , typed while the folder is being searched"
    echo "key ctrl+n"
    echo "type and so is this, in a new tab"
    echo "key ctrl+tab"
    echo "text 35 typed while the search was going on"
    echo "tabs 35"
    echo "folder wait"
    echo 'results 36 ".*total.*", when the search is over'
    echo "key ctrl+z"
    echo "key ctrl+tab"
    echo "key ctrl+w 2"
    echo "tabs 37 Ctrl+Z, and the new tab closed"

    # A line of the big file is opened like any other: the last of those
    # that are listed, four rows up from the end of the list.
    echo "click results:regex"
    ask 'total'
    echo "key down"
    echo "key pagedown 84"
    echo "key up 4"
    echo "key enter"
    echo "tabs 38 Enter on the last line that is listed of the big file"
    echo "status 38"
    echo "text 38"
    echo "screenshot screenshots/find-in-folder/10-big-file-opened.png"
    # With the file open in a tab, the search reads the tab, not the disk.
    echo "key ctrl+shift+f"
    echo "key enter"
    echo 'results 39 "total" again, with the big file in a tab'
} > $work/big.script
timeout 300 "$bin" $project/README.md --script $work/big.script --timing
echo "exit status $?"

chmod -R u+rwx $work
rm -rf $work
