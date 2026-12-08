// Counts how often each word appears in the text on standard input.
//
// minicode's cursor walk (demo/cursor-walk.script) moves through this file:
// its lines are a mix of long and short, and `report` is indented with tabs
// on purpose.

use std::collections::HashMap;
use std::io::{self, Read};

/// One word and the number of times it was seen.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    word: String,
    count: usize,
}

/// Splits `text` into lower-case words, dropping punctuation.
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase())
}

fn count(text: &str) -> Vec<Entry> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for word in words(text) {
        *counts.entry(word).or_insert(0) += 1;
    }
    let mut entries: Vec<Entry> = counts.into_iter().map(|(word, count)| Entry { word, count }).collect();
    // Most frequent first; words seen equally often go in alphabetical order.
    entries.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.word.cmp(&b.word)));
    entries
}

// This function came from a file indented with tabs.
fn report(entries: &[Entry], limit: usize) -> String {
	let total: usize = entries.iter().map(|e| e.count).sum();
	let mut out = String::new();
	for entry in entries.iter().take(limit) {
		let share = entry.count as f64 * 100.0 / total.max(1) as f64;
		if share >= 1.0 {
			out.push_str(&format!("{:>6} {:5.1}%  {}\n", entry.count, share, entry.word));
		} else {
			out.push_str(&format!("{:>6}         {}\n", entry.count, entry.word));
		}
	}
	out
}

fn main() -> io::Result<()> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    let entries = count(&text);
    if entries.is_empty() {
        eprintln!("no words on standard input");
        return Ok(());
    }
    print!("{}", report(&entries, 20));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(word: &str, count: usize) -> Entry {
        Entry { word: word.to_string(), count }
    }

    #[test]
    fn words_are_lower_case_and_keep_apostrophes() {
        let found: Vec<String> = words("Don't panic! DON'T.").collect();
        assert_eq!(found, ["don't", "panic", "don't"]);
    }

    #[test]
    fn empty_text_has_no_words() {
        assert_eq!(words("").count(), 0);
        assert_eq!(words(" ... \n\t").count(), 0);
        assert!(count("").is_empty());
    }

    #[test]
    fn most_frequent_words_come_first() {
        let entries = count("the cat and the dog and the bird");
        assert_eq!(entries[0], entry("the", 3));
        assert_eq!(entries[1], entry("and", 2));
        assert_eq!(entries[2..], [entry("bird", 1), entry("cat", 1), entry("dog", 1)]);
    }

    #[test]
    fn report_shows_a_share_only_for_common_words() {
        let mut entries = vec![entry("common", 199)];
        entries.push(entry("rare", 1));
        let text = report(&entries, 10);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "   199  99.5%  common");
        assert_eq!(lines[1], "     1         rare");
    }

    #[test]
    fn report_stops_at_the_limit() {
        let entries = count("a b c d e f g");
        assert_eq!(report(&entries, 3).lines().count(), 3);
        assert_eq!(report(&entries, 0), "");
    }
}
