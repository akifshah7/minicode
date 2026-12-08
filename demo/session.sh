#!/bin/bash
# Quits minicode with three tabs open and starts it again, several times:
# with nothing changed, with one of the files deleted and another cut short,
# with a file named on the command line, and with a session file that is
# not one. Prints the tab bar, the status line, the text and the tree at
# each stop, the session file as each run left it, and saves three pictures
# of the window in screenshots/session/.
#
#   cargo build --offline --release && demo/session.sh
#
# Works in scratch/session, which it removes again. The session is kept
# there too, with --session, and not where minicode keeps it otherwise.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/session
project=$work/project
rm -rf $work
mkdir -p $project/recipes $project/tools screenshots/session
rm -f screenshots/session/*.png
printf 'Garden notes\n\nTomatoes went in on the 3rd.\nBeans are up; the peas are not.\nWater the pots by the door.\n' > $project/notes.txt
seq -f 'Day %03g: watered, weeded, nothing else to report' 120 > $project/log.txt
printf '# To do\n\n- mend the gate\n- order seed potatoes\n- sharpen the shears\n- turn the compost\n' > $project/todo.md
printf 'Flour, water, salt, time.\n' > $project/recipes/bread.txt
printf 'Leeks and potatoes.\n' > $project/recipes/soup.txt
printf 'Spade, fork, shears.\n' > $project/tools/list.txt

run() { # run SCRIPT [FILE...]: one run of minicode, with a time limit
    script=$1; shift
    timeout 30 "$bin" "$@" --session $work/state --script demo/session/$script.script --size 860x424
    echo "exit status $?"
}
session() { # the session file, without the long path to this folder
    echo
    echo "the session file now:"
    sed "s|$PWD/$work/||; s/^/    /" $work/state
    echo
}

echo "--- 1. Started with notes.txt, log.txt and todo.md ---"
run 1-work-and-quit $project/notes.txt $project/log.txt $project/todo.md
session

echo "--- 2. Started again with no files named ---"
run 2-restart
if cmp -s screenshots/session/01-before-quit.png screenshots/session/02-after-restart.png; then
    echo "the picture after the restart is the same as the one before the quit, byte for byte"
else
    echo "the picture after the restart DIFFERS from the one before the quit"
fi
session

echo "--- 3. log.txt deleted and todo.md cut to its first line, then started again ---"
rm $project/log.txt
printf '# To do\n' > $project/todo.md
run 3-changed
session

echo "--- 4. Started with recipes/soup.txt named ---"
run 4-file-named $project/recipes/soup.txt
session

echo "--- 5. Started again with no files named ---"
run 5-last-quit

echo
echo "--- 6. Started with a session file that is not one ---"
printf 'shopping: leeks, potatoes\n' > $work/state
run 6-damaged

rm -rf $work
