#!/bin/bash
# Themes: the Rust and the Python file of demo/colours/ in the built-in
# light and dark themes, switched with Ctrl+T; the theme that was in use
# coming back on the next start; a theme file of the user's that changes
# some colours of each; the same file with two wrong lines, which is not
# used and is named in the status line; and a theme file that is not there.
# Prints which theme is in use and the status line at each stop, and the
# files involved. Pictures go to screenshots/themes/.
#
#   cargo build --offline --release && demo/themes.sh
#
# Works in scratch/themes, which it removes again.

cd "$(dirname "$0")/.." || exit 1
[ -n "$DISPLAY" ] || exec xvfb-run -a "$0" "$@"

bin=${MINICODE:-target/release/minicode}
work=scratch/themes
rm -rf $work
mkdir -p $work screenshots/themes
rm -f screenshots/themes/*.png
files="demo/colours/plates.rs demo/colours/words.py"
run() { # run SCRIPT ARGS...: minicode with a script from demo/themes/
    local script=$1
    shift
    timeout 60 "$bin" "$@" --script demo/themes/$script.script --size 1000x700
    echo "exit status $?"
}

echo "--- 1. The built-in themes, switched with Ctrl+T ---"
run both $files --settings $work/settings
echo "What is remembered, in $work/settings:"
sed 's/^/    /' $work/settings

echo
echo "--- 2. The next start, with another file named ---"
run next-start demo/colours/ring.c --settings $work/settings
printf 'minicode settings 1\ntheme light\n' > $work/settings

echo
echo "--- 3. A theme file of the user's ---"
echo "minicode --print-themes prints the built-in themes as a file to start from:"
"$bin" --print-themes | sed -n '1,13p; 14s/.*/    .../p' | sed 's/^/    /'
"$bin" --print-themes | awk 'END { print "    (" NR " lines)" }'
cat > $work/themes <<'THEMES'
# My colours: paper by day, navy by night. What is not named here stays
# as it is built in.
[light]
background              = #FDF6E3
current-line            = #F2EAD0
line-numbers-background = #EEE8D5
tree-background         = #F5EFDC
keyword                 = #8B1A8B

[dark]
background              = #0B1622
current-line            = #14263A
line-numbers-background = #0F1D2D
tree-background         = #0F1D2D
comment                 = #8FA8C0
string                  = #F0C674
THEMES
echo "The file used here, $work/themes:"
sed 's/^/    /' $work/themes
run own $files --themes $work/themes --settings $work/settings
printf 'minicode settings 1\ntheme light\n' > $work/settings

echo
echo "--- 4. The same file with two wrong lines ---"
cp $work/themes $work/themes.good
sed -i -e 's/^comment .*/comment                 = light blue/' \
    -e 's/^string  /strng   /' $work/themes
echo "The two lines, with their numbers:"
grep -n 'light blue\|strng' $work/themes | sed 's/^\([0-9]*\):/    \1: /'
run broken $files --themes $work/themes --settings $work/settings
echo "With the lines put right:"
cp $work/themes.good $work/themes
run mended $files --themes $work/themes --settings $work/settings

echo
echo "--- 5. A theme file that is not there ---"
run missing $files --themes $work/no-such-file --settings $work/settings

rm -rf $work
