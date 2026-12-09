//! Finding a file by a few letters of its name, as the quick opener does
//! (Ctrl+P): `apprs` finds `src/app/results.rs`.
//!
//! What is typed is a row of letters that have to be in the path in that
//! order, with anything between them; capitals and small letters are the
//! same. A space separates words, each of which has to be in the path
//! somewhere, in any order.
//!
//! Of all the ways the letters of a word can be laid on a path, the one
//! that scores highest counts, and the paths are listed by that score:
//!
//! * every letter that is found is worth `MATCH`;
//! * a letter at the start of something is worth more: the first letter
//!   of the file's name most (`AT_NAME`), then the first letter of a
//!   folder's name (`AT_PART`), a letter after `_`, `-`, `.` or the like
//!   (`AT_WORD`), and a capital after a small letter or a digit after a
//!   letter (`AT_HUMP`); for the first letter typed this counts `FIRST`
//!   times, since that is the one people take the most care over;
//! * a letter right after the one before it is worth at least `RUN`;
//! * letters of the path that are passed over between two letters that
//!   are found cost `GAP_START` for the first and `GAP_MORE` for each one
//!   after it. What is before the first letter and after the last is free;
//! * a capital that was typed and found as a capital is worth `SAME_CASE`.
//!
//! The best way is found with a table of one row per letter typed and one
//! column per letter of the path (`Matcher::lay`), which also says where
//! the letters were found, for picking them out in the list.

const MATCH: i32 = 16;
const AT_NAME: i32 = 10;
const AT_PART: i32 = 8;
const AT_WORD: i32 = 7;
const AT_HUMP: i32 = 6;
const FIRST: i32 = 2;
const RUN: i32 = 5;
const GAP_START: i32 = 3;
const GAP_MORE: i32 = 1;
const SAME_CASE: i32 = 1;
/// No way to get here. Far enough from the smallest number that the cost
/// of the gaps of the longest path can be taken off it.
const NONE: i32 = i32::MIN / 2;
/// Of a word that is typed, only this many letters are looked for, and of
/// a path only this many are looked at: the table has a cell for every
/// pair of them.
const WORD_MOST: usize = 64;
const PATH_MOST: usize = 4096;

/// A letter as it is compared: capitals and small letters are the same.
fn fold(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

/// Which bit of a `mask` stands for `c`: one for each letter and digit,
/// a few for the signs that file names have, one for everything else in
/// ASCII and one for everything outside it.
fn bit(c: char) -> u64 {
    let at = match fold(c) {
        c @ 'a'..='z' => c as u32 - 'a' as u32,
        c @ '0'..='9' => 26 + c as u32 - '0' as u32,
        '.' => 36,
        '/' => 37,
        '_' => 38,
        '-' => 39,
        c if c.is_ascii() => 40,
        _ => 41,
    };
    1 << at
}

/// Which letters are in `path`, a bit for each: a path that lacks a
/// letter that was typed need not be looked at any closer.
pub fn mask(path: &str) -> u64 {
    path.chars().fold(0, |mask, c| mask | bit(c))
}

/// What sort of letter a letter of a path is, for telling where
/// something starts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Slash,
    Small,
    Capital,
    Digit,
    /// A letter that is neither small nor capital.
    Letter,
    /// Anything else: `_`, `-`, `.`, a space.
    Sign,
}

impl Sort {
    fn of(c: char) -> Sort {
        match c {
            '/' => Sort::Slash,
            'a'..='z' => Sort::Small,
            'A'..='Z' => Sort::Capital,
            '0'..='9' => Sort::Digit,
            c if c.is_ascii() => Sort::Sign,
            c if c.is_lowercase() => Sort::Small,
            c if c.is_uppercase() => Sort::Capital,
            c if c.is_numeric() => Sort::Digit,
            c if c.is_alphabetic() => Sort::Letter,
            _ => Sort::Sign,
        }
    }
}

/// What was typed into the quick opener, ready to be looked for in one
/// path after another. It keeps its tables from one path to the next.
pub struct Matcher {
    /// The words that were typed, folded, and as they were typed.
    words: Vec<Vec<char>>,
    typed: Vec<Vec<char>>,
    /// The words as bytes, each letter small and capital, for looking
    /// through a path that is all ASCII; nothing for a word that has a
    /// letter from outside it, which such a path cannot have.
    bytes: Vec<Option<Vec<(u8, u8)>>>,
    /// The letters of all the words together, as `mask` has them.
    mask: u64,
    /// The path being looked at: its letters, the same folded, and
    /// where the file's name starts.
    path: Vec<char>,
    folded: Vec<char>,
    name_at: usize,
    /// The table: for letter `i` of the word found at letter `j` of the
    /// path, at `i * path.len() + j`, the best score up to there.
    table: Vec<i32>,
    /// For each letter of the word, the first and the last letter of
    /// the path that it can be at with the others in their places: the
    /// part of its row of the table that is filled in.
    bounds: Vec<(usize, usize)>,
}

impl Matcher {
    pub fn new(asked: &str) -> Matcher {
        let typed: Vec<Vec<char>> = asked
            .split_whitespace()
            .map(|word| word.chars().take(WORD_MOST).collect())
            .collect();
        let words: Vec<Vec<char>> = typed
            .iter()
            .map(|word| word.iter().map(|&c| fold(c)).collect())
            .collect();
        let mask = words.iter().flatten().fold(0, |mask, &c| mask | bit(c));
        let bytes = words
            .iter()
            .map(|word| {
                word.iter()
                    .map(|c| {
                        c.is_ascii()
                            .then(|| (*c as u8, c.to_ascii_uppercase() as u8))
                    })
                    .collect()
            })
            .collect();
        Matcher {
            bytes,
            words,
            typed,
            mask,
            path: Vec::new(),
            folded: Vec::new(),
            name_at: 0,
            table: Vec::new(),
            bounds: Vec::new(),
        }
    }

    /// Nothing was typed: every path will do.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// How well `path` answers what was typed; nothing if it does not.
    /// `mask` is `mask(path)`, worked out once for each path.
    pub fn score(&mut self, path: &str, mask: u64) -> Option<i32> {
        if mask & self.mask != self.mask {
            return None;
        }
        if self.words.is_empty() {
            return Some(0);
        }
        if !self.in_order(path) {
            return None;
        }
        self.take(path);
        let mut score = 0;
        for word in 0..self.words.len() {
            score += self.lay(word)?.0;
        }
        Some(score)
    }

    /// Which letters of `path` are the ones that were typed, counted in
    /// characters from 0 and in order: where the best way of laying each
    /// word on the path found its letters. Empty if the path does not
    /// answer.
    pub fn places(&mut self, path: &str) -> Vec<usize> {
        let mut places = Vec::new();
        if !self.in_order(path) {
            return places;
        }
        self.take(path);
        for word in 0..self.words.len() {
            let Some((_, end)) = self.lay(word) else {
                return Vec::new();
            };
            self.trace(word, end, &mut places);
        }
        places.sort_unstable();
        places.dedup();
        places
    }

    /// The letters of every word are in `path`, in order. This is what
    /// most paths fail at, so it is looked into before anything is
    /// worked out about the path.
    fn in_order(&self, path: &str) -> bool {
        if path.is_ascii() {
            let path = &path.as_bytes()[..path.len().min(PATH_MOST)];
            return self.bytes.iter().all(|word| {
                let Some(word) = word else {
                    return false;
                };
                let mut rest = path;
                word.iter().all(|&(small, capital)| {
                    let at = rest.iter().position(|&b| b == small || b == capital);
                    rest = &rest[at.map_or(rest.len(), |at| at + 1)..];
                    at.is_some()
                })
            });
        }
        self.words.iter().all(|word| {
            let mut letters = path.chars().take(PATH_MOST).map(fold);
            word.iter().all(|&c| letters.any(|letter| letter == c))
        })
    }

    /// Takes `path` as the one to look at.
    fn take(&mut self, path: &str) {
        self.path.clear();
        self.folded.clear();
        if path.is_ascii() {
            // Most paths: a letter is a byte, and the place of a byte
            // is the place of its letter.
            let bytes = &path.as_bytes()[..path.len().min(PATH_MOST)];
            self.path.extend(bytes.iter().map(|&b| b as char));
            self.folded
                .extend(bytes.iter().map(|&b| b.to_ascii_lowercase() as char));
            self.name_at = path.rfind('/').map_or(0, |slash| slash + 1);
            return;
        }
        self.name_at = 0;
        for c in path.chars().take(PATH_MOST) {
            self.path.push(c);
            self.folded.push(fold(c));
            if c == '/' {
                self.name_at = self.path.len();
            }
        }
    }

    /// What letter `j` of the path is worth as a start.
    fn start(&self, j: usize) -> i32 {
        if j == self.name_at {
            return AT_NAME;
        }
        let before = match j {
            0 => Sort::Slash,
            _ => Sort::of(self.path[j - 1]),
        };
        match (before, Sort::of(self.path[j])) {
            (Sort::Slash, _) => AT_PART,
            (Sort::Sign, Sort::Small | Sort::Capital | Sort::Digit | Sort::Letter) => AT_WORD,
            (Sort::Small, Sort::Capital) => AT_HUMP,
            (Sort::Small | Sort::Capital | Sort::Letter, Sort::Digit) => AT_HUMP,
            _ => 0,
        }
    }

    /// What letter `i` of word `word` is worth at letter `j` of the path
    /// for being there at all.
    fn found(&self, word: usize, i: usize, j: usize) -> i32 {
        let typed = self.typed[word][i];
        let same_case = typed != self.words[word][i] && typed == self.path[j];
        MATCH + SAME_CASE * i32::from(same_case)
    }

    /// Fills the table for word `word`. Returns the best score, and the
    /// letter of the path that the last letter of the word is at for it:
    /// the first such, if several are as good.
    fn lay(&mut self, word: usize) -> Option<(i32, usize)> {
        let (m, n) = (self.words[word].len(), self.path.len());
        // Where each letter can be at all: no earlier than the first
        // place that leaves the letters before it room before it, and
        // no later than the last that leaves room for those after it.
        self.bounds.clear();
        let mut from = 0;
        for &letter in &self.words[word] {
            let at = from + self.folded[from..].iter().position(|&c| c == letter)?;
            self.bounds.push((at, at));
            from = at + 1;
        }
        let mut to = n;
        for (i, &letter) in self.words[word].iter().enumerate().rev() {
            let at = self.folded[..to].iter().rposition(|&c| c == letter)?;
            self.bounds[i].1 = at;
            to = at;
        }
        self.table.clear();
        self.table.resize(m * n, NONE);
        for i in 0..m {
            let letter = self.words[word][i];
            let (first, last) = self.bounds[i];
            // The best score with the letter before this one found
            // somewhere before `j - 1`, the gap from there to `j - 1`
            // paid for. The letter before is at its first place at the
            // earliest, so that is where the gaps start.
            let mut over_gap = NONE;
            let start_at = if i == 0 {
                first
            } else {
                self.bounds[i - 1].0 + 1
            };
            for j in start_at..=last {
                if i > 0 && j >= 2 {
                    let left = self.table[(i - 1) * n + j - 2];
                    over_gap = (left - GAP_START).max(over_gap - GAP_MORE);
                }
                if j < first || self.folded[j] != letter {
                    continue;
                }
                let start = self.start(j);
                let before = if i == 0 {
                    start * FIRST
                } else {
                    let run = self.table[(i - 1) * n + j - 1] + start.max(RUN);
                    run.max(over_gap + start)
                };
                if before > NONE / 2 {
                    self.table[i * n + j] = before + self.found(word, i, j);
                }
            }
        }
        let (first, last) = self.bounds[m - 1];
        let row = &self.table[(m - 1) * n + first..=(m - 1) * n + last];
        let best = *row.iter().max()?;
        let end = first + row.iter().position(|&score| score == best)?;
        (best > NONE / 2).then_some((best, end))
    }

    /// Goes back through the table that `lay` filled for word `word`,
    /// from its last letter at letter `end` of the path, and adds where
    /// each letter was found to `places`.
    fn trace(&self, word: usize, end: usize, places: &mut Vec<usize>) {
        let (m, n) = (self.words[word].len(), self.path.len());
        let mut j = end;
        for i in (0..m).rev() {
            places.push(j);
            if i == 0 {
                break;
            }
            // How this cell got its score: from the letter before it
            // right next to it, or over a gap.
            let start = self.start(j);
            let before = self.table[i * n + j] - self.found(word, i, j);
            let above = &self.table[(i - 1) * n..i * n];
            if above[j - 1] + start.max(RUN) == before {
                j -= 1;
                continue;
            }
            let from = (0..j - 1).rev().find(|&from| {
                let gap = (j - 1 - from) as i32;
                above[from] - GAP_START - GAP_MORE * (gap - 1) + start == before
            });
            match from {
                Some(from) => j = from,
                // The table does not add up, which it always does.
                None => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(asked: &str, path: &str) -> Option<i32> {
        Matcher::new(asked).score(path, mask(path))
    }

    /// `path` with `[` `]` around the letters that were found.
    fn marked(asked: &str, path: &str) -> String {
        let places = Matcher::new(asked).places(path);
        let mut out = String::new();
        for (at, c) in path.chars().enumerate() {
            let here = places.contains(&at);
            let before = at > 0 && places.contains(&(at - 1));
            if here && !before {
                out.push('[');
            }
            if !here && before {
                out.push(']');
            }
            out.push(c);
        }
        if places.contains(&(path.chars().count().wrapping_sub(1))) {
            out.push(']');
        }
        out
    }

    /// `paths` as the opener lists them for `asked`: best first, and of
    /// two that are as good the shorter first.
    fn ranked(asked: &str, paths: &[&str]) -> Vec<String> {
        let mut matcher = Matcher::new(asked);
        let mut found: Vec<(i32, usize, &str)> = paths
            .iter()
            .filter_map(|path| Some((matcher.score(path, mask(path))?, path.len(), *path)))
            .collect();
        found.sort_by_key(|&(score, len, _)| (-score, len));
        found.iter().map(|(_, _, path)| path.to_string()).collect()
    }

    #[test]
    fn letters_in_order_find_a_path_and_say_where_they_are() {
        assert_eq!(
            marked("apprs", "src/app/results.rs"),
            "src/[app]/[r]e[s]ults.rs"
        );
        assert_eq!(marked("apprs", "src/app.rs"), "src/[app].[rs]");
        assert_eq!(marked("main", "src/main.rs"), "src/[main].rs");
        assert_eq!(marked("sm", "src/main.rs"), "[s]rc/[m]ain.rs");
        assert_eq!(marked("rs", "src/app/results.rs"), "src/app/results.[rs]");
        assert_eq!(marked("x", "src/main.rs"), "src/main.rs");
        assert_eq!(score("x", "src/main.rs"), None);
        assert_eq!(score("niam", "src/main.rs"), None, "the order counts");
        assert_eq!(score("mainn", "src/main.rs"), None, "each letter once");
        assert_eq!(score("", "src/main.rs"), Some(0));
        assert_eq!(score("  ", "src/main.rs"), Some(0));
        assert!(Matcher::new(" ").is_empty());
        assert!(!Matcher::new("a").is_empty());
        assert_eq!(score("a", ""), None);
        assert_eq!(marked("", "src/main.rs"), "src/main.rs");
    }

    #[test]
    fn the_best_matches_come_first() {
        // A name that starts with what was typed, before a folder that
        // does, before letters at the starts of two words, before
        // letters from the middle of a word.
        assert_eq!(
            ranked(
                "find",
                &[
                    "notes/unfinished.md",
                    "demo/find/tale.txt",
                    "src/find.rs",
                    "src/folder.rs",
                    "docs/a-fine-day.txt",
                ]
            ),
            [
                "src/find.rs",
                "demo/find/tale.txt",
                "docs/a-fine-day.txt",
                "notes/unfinished.md",
            ]
        );
        // Letters that are together, before the same letters apart.
        assert_eq!(
            ranked(
                "apprs",
                &["src/app/results.rs", "src/app.rs", "snapper/trees.txt"]
            ),
            ["src/app.rs", "src/app/results.rs", "snapper/trees.txt"]
        );
        // The starts of words, before letters inside them.
        assert_eq!(
            ranked(
                "fb",
                &["src/fabric.rs", "src/find_bar.rs", "src/FindBar.java"]
            ),
            ["src/find_bar.rs", "src/FindBar.java", "src/fabric.rs"]
        );
        // Of two that are as good, the shorter path.
        assert_eq!(
            ranked("mod", &["src/deep/down/mod.rs", "src/mod.rs"]),
            ["src/mod.rs", "src/deep/down/mod.rs"]
        );
        // The file's own name, before a folder of that name.
        assert_eq!(
            ranked("tree", &["tree/list.rs", "src/tree.rs"]),
            ["src/tree.rs", "tree/list.rs"]
        );
    }

    #[test]
    fn capitals_and_small_letters_are_the_same_but_a_capital_typed_prefers_one() {
        assert_eq!(marked("readme", "README.md"), "[README].md");
        assert_eq!(marked("README", "readme.txt"), "[readme].txt");
        assert_eq!(
            ranked("README", &["readme.md", "README.md"]),
            ["README.md", "readme.md"]
        );
        assert_eq!(
            score("readme", "readme.md"),
            score("readme", "README.md"),
            "small letters ask for neither"
        );
        // Outside ASCII too.
        assert_eq!(marked("über", "docs/Über uns.txt"), "docs/[Über] uns.txt");
        assert_eq!(marked("ÜU", "docs/über uns.txt"), "docs/[ü]ber [u]ns.txt");
        assert_eq!(score("é", "docs/cafe.txt"), None);
    }

    #[test]
    fn words_are_looked_for_one_by_one_in_any_order() {
        assert_eq!(
            marked("results app", "src/app/results.rs"),
            "src/[app]/[results].rs"
        );
        assert_eq!(marked("rs main", "src/main.rs"), "src/[main].[rs]");
        assert_eq!(score("main py", "src/main.rs"), None);
        assert_eq!(
            score("main rs", "src/main.rs"),
            Some(score("main", "src/main.rs").unwrap() + score("rs", "src/main.rs").unwrap())
        );
        // A slash is a letter like any other.
        assert_eq!(
            marked("app/re", "src/app/results.rs"),
            "src/[app/re]sults.rs"
        );
        assert_eq!(score("app/x", "src/app/results.rs"), None);
    }

    #[test]
    fn the_mask_rules_out_only_what_cannot_match() {
        for (asked, path) in [
            ("apprs", "src/app/results.rs"),
            ("A_b-9.", "a_B-9.txt"),
            ("é+", "É+.txt"),
            ("x y", "y/x"),
        ] {
            let all = !0;
            let with_all = Matcher::new(asked).score(path, all);
            assert!(with_all.is_some(), "{asked:?} in {path:?}");
            assert_eq!(score(asked, path), with_all, "{asked:?} in {path:?}");
        }
        assert_eq!(
            Matcher::new("q").score("src/main.rs", mask("src/main.rs")),
            None
        );
        assert_eq!(mask("abc") & mask("xyz"), 0);
        assert_eq!(mask("aBc"), mask("Abc"));
    }

    /// A random number generator, the same every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// The score of laying `word` on `path` with its letters at `at`, by
    /// the rules at the top of this file and nothing else.
    fn by_the_rules(word: &[char], path: &[char], at: &[usize]) -> i32 {
        let name_at = path.iter().rposition(|&c| c == '/').map_or(0, |at| at + 1);
        let start = |j: usize| {
            let c = path[j];
            match j.checked_sub(1).map(|b| path[b]) {
                _ if j == name_at => AT_NAME,
                None | Some('/') => AT_PART,
                Some(b) if !b.is_alphanumeric() && c.is_alphanumeric() => AT_WORD,
                Some(b) if b.is_lowercase() && c.is_uppercase() => AT_HUMP,
                Some(b) if b.is_alphabetic() && c.is_numeric() => AT_HUMP,
                _ => 0,
            }
        };
        let mut score = 0;
        for (i, &j) in at.iter().enumerate() {
            score += MATCH;
            if word[i] != fold(word[i]) && word[i] == path[j] {
                score += SAME_CASE;
            }
            score += match i {
                0 => start(j) * FIRST,
                _ if j == at[i - 1] + 1 => start(j).max(RUN),
                _ => start(j) - GAP_START - GAP_MORE * (j - at[i - 1] - 2) as i32,
            };
        }
        score
    }

    /// Every way of laying `word` on `path`, tried one by one: the best
    /// score there is.
    fn best_by_trying(word: &[char], path: &[char]) -> Option<i32> {
        fn go(word: &[char], path: &[char], at: &mut Vec<usize>, best: &mut Option<i32>) {
            if at.len() == word.len() {
                let score = by_the_rules(word, path, at);
                *best = Some(best.map_or(score, |b: i32| b.max(score)));
                return;
            }
            let from = at.last().map_or(0, |last| last + 1);
            for j in from..path.len() {
                if fold(path[j]) == fold(word[at.len()]) {
                    at.push(j);
                    go(word, path, at, best);
                    at.pop();
                }
            }
        }
        let mut best = None;
        go(word, path, &mut Vec::new(), &mut best);
        best
    }

    #[test]
    fn the_table_finds_the_best_of_all_the_ways_and_the_places_are_that_way() {
        let letters: Vec<char> = "aabBcA/_.1éÉ二".chars().collect();
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut matched = 0;
        for round in 0..20_000 {
            let path: Vec<char> = (0..rng.below(14))
                .map(|_| letters[rng.below(letters.len())])
                .collect();
            let word: Vec<char> = (0..1 + rng.below(4))
                .map(|_| letters[rng.below(letters.len())])
                .collect();
            let (path_text, word_text): (String, String) =
                (path.iter().collect(), word.iter().collect());
            let expected = best_by_trying(&word, &path);
            let mut matcher = Matcher::new(&word_text);
            let got = matcher.score(&path_text, mask(&path_text));
            assert_eq!(
                got, expected,
                "round {round}: {word_text:?} in {path_text:?}"
            );
            let places = matcher.places(&path_text);
            match expected {
                None => assert!(places.is_empty()),
                Some(best) => {
                    matched += 1;
                    assert_eq!(places.len(), word.len(), "{word_text:?} in {path_text:?}");
                    assert_eq!(
                        by_the_rules(&word, &path, &places),
                        best,
                        "round {round}: {word_text:?} in {path_text:?} at {places:?}"
                    );
                }
            }
        }
        assert!(matched > 2_000, "only {matched} of the rounds had a match");
    }

    /// Not part of the normal run: where the time goes when 200,000
    /// paths are looked through.
    ///   cargo test --offline --release -- --ignored --nocapture fuzzy_timing
    #[test]
    #[ignore = "timing run on 200,000 paths"]
    fn fuzzy_timing() {
        use std::time::Instant;
        let words = [
            "app", "results", "opener", "main", "find", "folder", "tree", "rope",
        ];
        let paths: Vec<String> = (0..200_000usize)
            .map(|n| {
                let (a, b) = (words[n % 8], words[n / 8 % 8]);
                format!("crates/c{:03}/src/{a}/{b}_{n}.rs", n % 400)
            })
            .collect();
        let masks: Vec<u64> = paths.iter().map(|path| mask(path)).collect();
        for asked in ["c", "cra", "crates", "apprs", "src/app/r", "zq"] {
            let mut matcher = Matcher::new(asked);
            let start = Instant::now();
            let in_order = paths.iter().filter(|path| matcher.in_order(path)).count();
            let t_order = start.elapsed();
            let start = Instant::now();
            for path in &paths {
                matcher.take(path);
            }
            let t_take = start.elapsed();
            let start = Instant::now();
            let mut sum = 0i64;
            for (path, &mask) in paths.iter().zip(&masks) {
                sum += matcher.score(path, mask).unwrap_or(0) as i64;
            }
            let t_all = start.elapsed();
            println!(
                "{asked:10} in order {in_order:>6} {t_order:>9.2?}, taken {t_take:>9.2?}, \
                 scored {t_all:>9.2?} (sum {sum})"
            );
        }
    }

    #[test]
    fn a_very_long_word_or_path_is_looked_at_up_to_a_limit() {
        let long_path = format!("{}/end.rs", "a/".repeat(PATH_MOST));
        assert_eq!(score("end", &long_path), None, "past the limit");
        assert!(score("aaa", &long_path).is_some());
        let long_word = "a".repeat(WORD_MOST + 10);
        let path = "a".repeat(WORD_MOST);
        assert!(
            score(&long_word, &path).is_some(),
            "only the first letters count"
        );
        assert_eq!(Matcher::new(&long_word).places(&path).len(), WORD_MOST);
    }
}
