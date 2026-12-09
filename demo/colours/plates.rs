//! A stack of plates, to show minicode's colours for Rust.

use std::fmt;

/* A block comment runs over lines
   and can /* nest */ inside itself,
   so this line is still comment. */
#[derive(Debug, Clone, PartialEq)]
pub struct Plate<'a> {
    label: &'a str,
    weight: f64,
}

const MAX_PLATES: usize = 0x20;

impl fmt::Display for Plate<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} ({:.1} g)", self.label, self.weight)
    }
}

fn main() {
    let help = r#"A raw string keeps "quotes" and \n as they are,
and runs on to its closing mark."#;
    let text = "An ordinary string with a tab\t, a quote \" and
a second line; // this is not a comment";
    let mut stack: Vec<Plate> = Vec::with_capacity(MAX_PLATES);
    for (n, label) in ["dinner", "side", "saucer"].iter().enumerate() {
        stack.push(Plate { label, weight: 480.0 / (n + 1) as f64 });
    }
    'outer: while let Some(top) = stack.pop() {
        if top.weight < 1e2 && top.label != "saucer" {
            break 'outer;
        }
        let mark = if top.label.contains('s') { 's' } else { '\n' };
        println!("{top}: {mark}");
    }
    println!("{help}\n{text}");
}
