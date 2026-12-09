#!/bin/bash
# Big files: one that is read while the window is open. First a Python
# file of 35 MB on the disk: what the status line says meanwhile, keys
# that move, a key that would edit and a save, both refused, and a line
# asked for that is not there yet. Then 390 MB, which is on no disk: the
# same file eleven times over, through a pipe (`minicode -`), with keys
# while it is read, and afterwards the end, the start, the pages, the
# wheel, the minimap and a line by its number. Then a pipe that stops
# half-way, for two pictures; text of other kinds through the pipe (CR LF
# line ends, both kinds, UTF-16, Latin-1 that shows as such only after
# 300 MB); and one that is no text after 20 MB. Prints the status line at
# each stop and how long the frames, the keys and the looks for more of
# the file took. Pictures go to screenshots/big-file/.
#
#   cargo build --offline --release && demo/big-file.sh
#
# Works in scratch/big-file, 35 MB, which it removes again. The text of
# 390 MB is in memory only, and takes about 430 MB of it.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin="${MINICODE:-target/release/minicode}"
work=scratch/big-file
rm -rf $work
mkdir -p $work screenshots/big-file
rm -f screenshots/big-file/*.png

awk 'BEGIN {
    print "#!/usr/bin/env python3"
    for (n = 0; n < 150000; n++) {
        printf "def total_%d(limit):\n    \"\"\"Adds up the numbers below limit, each multiplied by %d.\"\"\"\n", n, n
        printf "    total = 0\n    for i in range(limit):\n        total += i * %d  # not \"a string\"\n", n
        printf "    print(f\"total_%d is {total}\")\n    return total\n\n\n", n
    }
}' > $work/part.py
ls -l $work/part.py | awk '{ printf "part.py: %.1f MB, ", $5 / 1e6 }'; wc -l < $work/part.py | awk '{ print $1 " lines" }'

# The file eleven times over, which is on no disk.
big() {
    for ((i = 0; i < 11; i++)); do cat $work/part.py; done
}
# A while of doing nothing: TICKS ticks, each a slice of the work that
# is left on the text there is.
idle() {
    for ((i = 0; i < $1; i++)); do echo "hold 1"; done
}
run() {
    timeout 300 "$bin" "$@" --no-tree --timing 2>&1 | cut -c1-400
    echo "exit status ${PIPESTATUS[0]}"
}

echo
echo "--- 1. A file of 35 MB on the disk, with keys while it is read ---"
run $work/part.py --script demo/big-file/on-disk.script --size 1000x700
cmp -s <(awk 'NR <= 3' $work/part.py) <(printf '#!/usr/bin/env python3\ndef total_0(limit):\n    """Adds up the numbers below limit, each multiplied by 0."""\n') \
    && echo "part.py starts as it did"

echo
echo "--- 2. 390 MB through a pipe, with keys while it is read ---"
big | run - --script demo/big-file/while-reading.script --size 1000x700

echo
echo "--- 3. The same, and then all through it ---"
{
    cat demo/big-file/all-through.script
    # The picture is of the text read through for its colours, which
    # takes the ticks of a second or two after the last key.
    idle 1700
    echo "screenshot screenshots/big-file/03-all-of-it.png"
    echo "key ctrl+f"
    echo "type total_149999"
    echo "key enter"
    echo "find 25 looked for in all of it"
} > $work/all-through.script
big | run - --script $work/all-through.script --size 1000x700

echo
echo "--- 4. A pipe that stops after 100 MB for a while ---"
{
    cat demo/big-file/stops.script
    idle 500
    echo "key ctrl+end"
    echo "key pageup"
    echo "screenshot screenshots/big-file/01-while-it-is-read.png"
    echo "type x"
    echo "screenshot screenshots/big-file/02-not-edited-meanwhile.png"
    echo "key ctrl+home"
    echo "reading wait"
    echo "status 34 when all of it has been read"
} > $work/stops.script
{ big | head -c 100000000; sleep 7; big | tail -c +100000001; } \
    | run - --script $work/stops.script --size 860x420
ls $work/early.py 2> /dev/null || echo "no early.py was written"

echo
echo "--- 5. Other kinds of text through the pipe ---"
echo "CR LF line ends:"
big | sed 's/$/\r/' | run - --script demo/big-file/kinds.script --size 1000x200
echo "Every third line end CR LF:"
big | sed '0~3s/$/\r/' | run - --script demo/big-file/kinds.script --size 1000x200
echo "UTF-16:"
big | iconv -f utf-8 -t utf-16 | run - --script demo/big-file/kinds.script --size 1000x200
echo "Latin-1, which the first 300 MB do not show:"
{ big | head -c 300000000; printf '\n# caf\xe9 au lait\n'; big | head -c 50000000; } \
    | run - --script demo/big-file/kinds.script --size 1000x200

echo
echo "--- 6. No text after 20 MB ---"
{ head -c 20000000 $work/part.py; printf 'x\0y'; head -c 3000000 $work/part.py; } \
    | run - README.md --script demo/big-file/no-text.script --size 1000x300

rm -rf $work
