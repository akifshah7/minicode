#!/bin/bash
# Runs minicode through the awkward file cases, one script each, and saves a
# picture of the window for every step in screenshots/. Then kills the editor
# while it is saving, several times, and checks the file on disk is whole.
#
#   cargo build --offline --release && demo/file-cases.sh
#
# Works in scratch/cases, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/cases
chmod -R u+rwx $work 2>/dev/null
rm -rf $work
mkdir -p $work screenshots
rm -f screenshots/*.png

run() { # run FILE SCRIPT: one case, with a time limit
    timeout 30 "$bin" "$1" --script "demo/file-cases/$2.script" --size 860x224 --no-tree
    echo "   exit status $?"
}
when_shown() { # when_shown PICTURE COMMAND...: act once the script has taken PICTURE
    for _ in $(seq 200); do [ -s "screenshots/$1" ] && break; sleep 0.05; done
    shift; "$@"
}

echo "1. A path that does not exist"
run $work/fresh.txt new-file
echo "   on disk now: $(cat -A $work/fresh.txt)"

echo "2. A folder"
mkdir $work/a-folder
run $work/a-folder folder
echo "   the folder holds: $(ls -A $work/a-folder | wc -l) files"

echo "3. A binary file"
head -c 3000 "$bin" > $work/program.bin
before=$(md5sum < $work/program.bin)
run $work/program.bin binary
[ "$before" = "$(md5sum < $work/program.bin)" ] && echo "   the binary file is unchanged"

echo "4. Saving a read-only file"
printf 'original line\n' > $work/locked.txt
chmod 444 $work/locked.txt
run $work/locked.txt read-only &
when_shown 6-read-only-save-refused.png echo "   on disk after the refused save: $(cat -A $work/locked.txt)"
chmod 644 $work/locked.txt
wait
echo "   on disk after the second save: $(cat -A $work/locked.txt | tr '\n' ' ')"

echo "5. Saving into a folder that does not exist"
run $work/not-yet/notes.txt missing-folder &
when_shown 9-missing-folder-save-refused.png mkdir $work/not-yet
wait
echo "   on disk after the second save: $(cat -A $work/not-yet/notes.txt)"

echo "6. Saving in a folder that allows no new files"
mkdir $work/locked-folder
printf 'original line\n' > $work/locked-folder/file.txt
chmod 555 $work/locked-folder
run $work/locked-folder/file.txt locked-folder
chmod 755 $work/locked-folder
echo "   on disk: $(cat -A $work/locked-folder/file.txt)"

echo "7. Killing the editor while it saves an 8 MB file over and over"
big=$work/big.txt
for _ in $(seq 150); do printf 'type x\nkey ctrl+s\n'; done > $work/saves.script
for round in 1 2 3 4 5 6; do
    yes 'a line of ordinary text for the crash test, forty-odd bytes' | head -c 8000000 > $big
    size=$(stat -c %s $big)
    sum=$(md5sum < $big)
    "$bin" $big --script $work/saves.script --no-tree &
    editor=$!
    sleep 0.$((1 + round * 13 % 7))$((round * 3 % 10))
    kill -9 $editor 2>/dev/null && killed="killed" || killed="had already finished"
    wait $editor 2>/dev/null
    saves=$(($(stat -c %s $big) - size))
    whole=NO
    if [ $saves -ge 0 ] && [ "$(head -c $saves $big | tr -d x | wc -c)" = 0 ] &&
        [ "$(tail -c $size $big | md5sum)" = "$sum" ]; then whole=yes; fi
    left=$(ls -A $work | grep -c 'minicode-.*tmp')
    # The next save that succeeds clears away what the dead one left.
    printf 'type y\nkey ctrl+s\n' > $work/one-save.script
    timeout 30 "$bin" $big --script $work/one-save.script --no-tree
    after=$(ls -A $work | grep -c 'minicode-.*tmp')
    echo "   round $round: $killed after $saves complete saves; file whole: $whole; half-written copies beside it: $left, after the next save: $after"
done

rm -rf $work
echo "Pictures:"
ls screenshots
