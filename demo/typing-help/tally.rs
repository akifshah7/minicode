//! Tallies words, to show minicode's typing help in Rust.

use std::collections::HashMap;

fn tally(text: &str) -> HashMap<&str, usize> {
    let mut seen = HashMap::new();
    let skip = ["}", ")"]; // brackets as words do not count, nor in here: }
    for word in text.split_whitespace() {
        if !skip.contains(&word) {
            *seen.entry(word).or_insert(0) += 1;
        }
    }
    seen
}

fn main() {
    let seen = tally("the cat ) and the hat }");
    if seen.len() > 3 {
        report(&seen);
