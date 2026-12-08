#!/bin/bash
# Works with tabs on copies of demo/notes.txt and demo/sample.rs: two files
# from the command line, a third made with New and named with Save As,
# switching with Ctrl+Tab and by clicking, and closing with and without
# unsaved changes. Prints the tab bar and the status line at each stop,
# saves a picture of the window in screenshots/tabs/, then shows what the
# session left on disk.
#
#   cargo build --offline --release && demo/tabs.sh
#
# Works in scratch/tabs, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

work=scratch/tabs
rm -rf $work
mkdir -p $work screenshots/tabs
rm -f screenshots/tabs/*.png
cp demo/notes.txt demo/sample.rs $work/

timeout 60 "${MINICODE:-target/release/minicode}" $work/notes.txt $work/sample.rs \
    --script demo/tabs.script --size 720x424 --no-tree
echo "exit status $?"

echo
echo "What the session changed in notes.txt (diff demo/notes.txt, the saved copy):"
diff demo/notes.txt $work/notes.txt
echo
echo "sample.rs was only looked at:"
cmp demo/sample.rs $work/sample.rs && echo "   unchanged"
echo
echo "todo.txt, made with New and Save As (the line typed before Ctrl+W twice is not in it):"
cat -A $work/todo.txt

rm -rf $work
