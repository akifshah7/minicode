#!/bin/bash
# Works with the file tree on a small project made for the purpose: folders
# opened and closed, files opened in tabs by clicking them, a folder that may
# not be read, a file deleted behind the editor's back, a folder of 12,000
# files, the tree hidden and shown, and a new file that appears in it when
# saved. Prints the tree at each stop and saves a picture of the window in
# screenshots/file-tree/, then shows what the session left on disk.
#
#   cargo build --offline --release && demo/file-tree.sh
#
# Works in scratch/tree, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

work=scratch/tree
project=$work/project
chmod -R u+rwx $work 2>/dev/null
rm -rf $work
mkdir -p $project/docs $project/src/util $project/empty $project/photos $project/private \
    screenshots/file-tree
rm -f screenshots/file-tree/*.png
cp demo/notes.txt $project/docs/notes.txt
printf -- '- nothing yet\n' > $project/docs/todo.txt
cp demo/sample.rs $project/src/sample.rs
printf 'pub fn shout(text: &str) -> String {\n    text.to_uppercase()\n}\n' > $project/src/util/strings.rs
printf 'A project made by demo/file-tree.sh to show the file tree.\n' > $project/README.md
printf 'all:\n\trustc src/sample.rs\n' > $project/Makefile
printf 'sample\n' > $project/.gitignore
printf 'dear diary\n' > $project/private/diary.txt
chmod 000 $project/private
seq -f "$project/photos/img-%05g.jpg" 12000 | xargs touch

when_shown() { # when_shown PICTURE COMMAND...: act once the script has taken PICTURE
    for _ in $(seq 200); do [ -s "screenshots/file-tree/$1" ] && break; sleep 0.05; done
    shift; "$@"
}

timeout 60 "${MINICODE:-target/release/minicode}" $project/README.md \
    --script demo/file-tree.script --size 944x424 &
when_shown 06-unreadable-folder.png rm $project/docs/todo.txt
wait
echo "exit status $?"

echo
echo "docs afterwards (todo.txt was not made again by the click on it):"
ls $project/docs
echo
echo "docs/shopping.txt, made with New and Save As:"
cat -A $project/docs/shopping.txt
echo

chmod -R u+rwx $work
rm -rf $work
