#!/bin/bash
# Makes the folder of 20,000 files that demo/quick-open.sh and
# demo/find-files.sh work in: ten packages of 2,000 files each, the names
# of an editor's sources beside them, a `target` with twice as many files
# as the packages, built from them, and a `.git` with 15,000. Everything
# in it is made here or copied from demo/, so that it is the same folder
# whatever else changes.
#
#   demo/quick-open/big-folder.sh DIR [text]
#
# Nearly all the files are empty: only their names matter, and a file
# with anything in it takes 4 KB of the disk. With `text`, a thousand of
# the package files and the thousand files that `target` has of them get
# a few lines each, for a search to find (8 MB more).

cd "$(dirname "$0")/../.." || exit 1
big=$1
text=${2:-}
[ -n "$big" ] || { echo "usage: $0 DIR [text]" >&2; exit 2; }

# What stands for the sources of an editor: these names, each with the
# same small program in it, and a text of 200,000 lines.
mkdir -p $big/src/app $big/src/editor $big/src/syntax
for name in app app/opener app/results brackets canvas colour document editor editor/assist \
    event files find folder font fuzzy ignore main png regex rope script sdl session settings \
    syntax syntax/c syntax/json syntax/markdown syntax/python syntax/rust theme tree; do
    cp demo/sample.rs $big/src/$name.rs
done
cp demo/notes.txt $big/src/glyphs.txt
cp demo/colours/guide.md $big/README.md
printf '[package]\nname = "big"\nversion = "0.1.0"\nedition = "2024"\n' > $big/Cargo.toml
awk 'BEGIN { for (n = 1; n <= 200000; n++) printf "let line_%d = %d;\n", n, n * n }' > $big/src/numbers.rs

# 20,000 files in ten packages. The same names are in `target` twice
# over, as what was built from them, and `.git` has 15,000 files of its
# own. Each line is a path, then what the file says with `|` for its line
# breaks, if it says anything.
awk -v text="$text" 'BEGIN {
    split("billing search auth gateway reports mailer scheduler storage metrics catalog", package, " ")
    split("invoice user order session token report message job blob event", thing, " ")
    split("parser router handler client server cache queue index model view config schema loader writer reader mapper filter builder runner tester", part, " ")
    for (p = 1; p <= 10; p++) for (t = 1; t <= 10; t++) for (k = 1; k <= 20; k++) for (n = 0; n < 10; n++) {
        name = thing[t] "_" part[k] (n % 6 ? "_" n % 6 : "")
        hash = sprintf("%08x", (p * 7919 + t * 104729 + k * 1299709 + n * 15485863) % 4294967296)
        where = n < 6 ? "src" : n < 9 ? "tests" : "docs"
        source = "packages/" package[p] "/" where "/" thing[t] "/" name (n < 9 ? ".rs" : ".md")
        built = "target/debug/deps/" package[p] "_" name "-" hash
        says = text != "" && n == 0 && k <= 10
        print source (says ? "\t//! The " part[k] " of the " thing[t] "s of " package[p] ".||pub fn " name "(input: &str) -> Option<usize> {|    input.find(\"" thing[t] "\")|}|" : "")
        print built ".d" (says ? "\t" built ".rmeta: " source "||" built ".d: " source "||" source ":|" : "")
        print "target/debug/incremental/" package[p] "/" name "-" hash "-query-cache.bin"
    }
    for (n = 0; n < 15000; n++) {
        hash = sprintf("%08x%08x", n * 2654435761 % 4294967296, n * 40503 % 4294967296)
        print ".git/objects/" substr(hash, 1, 2) "/" substr(hash, 3)
    }
}' > $big.names
(
    cd $big || exit 1
    cut -f1 ../$(basename $big).names | sed 's|/[^/]*$||' | sort -u | xargs mkdir -p
    cut -f1 ../$(basename $big).names | xargs touch
    awk -F'\t' 'NF > 1 { gsub(/\|/, "\n", $2); printf "%s", $2 > $1; close($1) }' ../$(basename $big).names
    mkdir -p .git/info .git/refs/heads tools/bench/target/release
    printf 'ref: refs/heads/main\n' > .git/HEAD
    printf '/notes-to-self.txt\n' > .git/info/exclude
    printf '/target\n*.log\n' > .gitignore
    # As cargo marks what it builds into.
    tag='Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n'
    printf "$tag" > target/CACHEDIR.TAG
    # A second `target`, which no .gitignore names.
    printf "$tag" > tools/bench/target/CACHEDIR.TAG
    touch tools/bench/target/release/app_results tools/bench/bench.rs
    touch notes-to-self.txt build.log packages/billing/billing.log
)
rm $big.names
count() { find "$@" -type f | wc -l; }
echo "files in the folder: $(count $big), of them $(count $big/target) in target," \
    "$(count $big/.git) in .git, $(count $big/tools/bench/target) in tools/bench/target"
echo "in target, $(find $big/target -name 'billing_invoice_parser*' | wc -l) files are called" \
    "billing_invoice_parser..., and $(find $big/target -name '*query-cache*' | wc -l) ...query-cache.bin"
echo "the folder takes $(du -sm $big | cut -f1) MB"
