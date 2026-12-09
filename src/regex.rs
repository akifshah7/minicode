//! Regular expressions for the find bar, written here from the ground up.
//!
//! A pattern is read into a tree (`Parser`), the tree is turned into a
//! short program of instructions (`Compiler`), and the program is run over
//! the text by a machine that follows every way the pattern could still
//! match at the same time, one character of text after the other
//! (`Finder`). It never goes back in the text to try another way, so the
//! time it takes grows with the length of the text times the length of the
//! pattern and with nothing else: `(a+)+b` over a long line of `a`s is
//! read once, like any other. For the same reason there is nothing here
//! that would need going back: no `\1` and no lookahead.
//!
//! Which hit is found is what Perl and JavaScript would find: the first
//! place in the text where the pattern fits, and there the first way it
//! fits, taking alternatives from the left and repeats greedy unless a
//! `?` follows them. The one difference: a `*` or `+` that has gone round
//! once without taking any text does not go round again.
//!
//! What can be written:
//!
//! ```text
//! a            the character itself       \. \* \\   a sign as itself
//! .            any character but a line break
//! [abc] [a-z]  one of these               [^abc]     none of these
//! \d \w \s     a digit, a character of a word (letter, digit, _), a blank
//! \D \W \S     anything but those         \n \t      line break, tab
//! \xHH \u{H}   a character by its number
//! (ab)         a group, numbered from 1   (?:ab)     a group without number
//! a|b          this or that
//! a* a+ a?     none or more, one or more, one or none; a*? a+? a?? few
//! a{3} a{2,} a{2,5}                       that many; a{2,5}? few
//! ^ $          the start and the end of a line
//! \b \B        where a word starts or ends, and where none does
//! ```

use crate::find::{char_before, commonness, find_either, fold, is_word, utf8_len};
use crate::rope::Rope;
use std::ops::Range;

/// The longest program a pattern may make. `a{1000}` makes a thousand
/// instructions, and the machine may have to look at all of them for
/// every character of the text.
const MOST_INSTS: usize = 10_000;
/// The highest number in `{ }`.
const MOST_REPEATS: u32 = 1000;
/// How deep groups may be inside each other.
const MOST_DEPTH: usize = 100;
/// What a hit, a character of text gone over by the machine and each way
/// of matching that is open there take off the budget of `Finder::run`:
/// as much as that many bytes of text cost a plain search.
const HIT_COST: usize = 16;
const PLACE_COST: usize = 10;
const THREAD_COST: usize = 8;
/// The same for setting out from a new place in the text.
const START_COST: usize = 14;
/// A place in the text that a group was not part of.
pub const NOWHERE: usize = usize::MAX;

/// Something that holds at a place between two characters, without
/// taking any text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    LineStart,
    LineEnd,
    WordEdge,
    NotWordEdge,
    /// Not between two characters of a word: what "Whole word" asks of
    /// both ends of a hit.
    NotInWord,
}

impl Look {
    fn holds(self, prev: Option<char>, cur: Option<char>) -> bool {
        let word = |c: Option<char>| c.is_some_and(is_word);
        match self {
            Look::LineStart => prev.is_none_or(|c| c == '\n'),
            Look::LineEnd => cur.is_none_or(|c| c == '\n'),
            Look::WordEdge => word(prev) != word(cur),
            Look::NotWordEdge => word(prev) == word(cur),
            Look::NotInWord => !(word(prev) && word(cur)),
        }
    }
}

/// A part of what stands between `[` and `]`. The flag says whether the
/// characters of that kind are meant, or all the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

impl Item {
    fn has(self, c: char) -> bool {
        match self {
            Item::Range(lo, hi) => lo <= c && c <= hi,
            Item::Digit(is) => c.is_ascii_digit() == is,
            Item::Word(is) => is_word(c) == is,
            Item::Space(is) => c.is_whitespace() == is,
        }
    }
}

/// The small letter and the capital of `c`, where each is one character.
fn other_cases(c: char) -> [char; 2] {
    let single = |first: Option<char>, second: Option<char>| match (first, second) {
        (Some(only), None) => only,
        _ => c,
    };
    let (mut lower, mut upper) = (c.to_lowercase(), c.to_uppercase());
    [
        single(lower.next(), lower.next()),
        single(upper.next(), upper.next()),
    ]
}

/// A set of characters: `[a-z_]`, `\d`, `[^"]`.
#[derive(Clone, Debug, PartialEq)]
struct Class {
    items: Vec<Item>,
    negated: bool,
    /// Capitals and small letters are the same.
    fold: bool,
    /// Which of the first 128 characters are in the set, worked out once.
    ascii: u128,
}

impl Class {
    fn new(items: Vec<Item>, negated: bool, fold: bool) -> Class {
        let mut class = Class {
            items,
            negated,
            fold,
            ascii: 0,
        };
        for code in 0..128u8 {
            if class.holds(code as char) {
                class.ascii |= 1 << code;
            }
        }
        class
    }

    fn holds(&self, c: char) -> bool {
        let listed = |c: char| self.items.iter().any(|item| item.has(c));
        let inside = listed(c) || (self.fold && other_cases(c).into_iter().any(listed));
        inside != self.negated
    }

    fn has(&self, c: char) -> bool {
        match c as u32 {
            code @ 0..128 => self.ascii >> code & 1 == 1,
            _ => self.holds(c),
        }
    }

    /// Whether a character past the first 128 can be in the set.
    fn beyond_ascii(&self) -> bool {
        self.negated
            || self.fold
            || self.items.iter().any(|item| match item {
                Item::Range(_, hi) => !hi.is_ascii(),
                Item::Digit(is) => !is,
                Item::Word(_) | Item::Space(_) => true,
            })
    }
}

/// A pattern as it was written, in the shape of a tree.
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Class),
    Look(Look),
    /// With its number if it has one.
    Group(Box<Node>, Option<usize>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: u32,
        /// None for no limit.
        max: Option<u32>,
        greedy: bool,
    },
}

/// Reads a pattern. What is wrong with one that cannot be read is said in
/// no more words than the find bar has room for where its count stands.
struct Parser {
    chars: Vec<char>,
    at: usize,
    /// How many numbered groups have been opened so far.
    groups: usize,
    depth: usize,
    fold: bool,
}

/// What `\` and a letter stand for.
enum Escape {
    Char(char),
    Item(Item),
    Look(Look),
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.peek() == Some(c);
        self.at += is as usize;
        is
    }

    fn pattern(&mut self) -> Result<Node, String> {
        let node = self.alt()?;
        match self.peek() {
            Some(_) => Err(") without a (".to_string()),
            None => Ok(node),
        }
    }

    fn alt(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.concat()?];
        while self.eat('|') {
            branches.push(self.concat()?);
        }
        Ok(match branches.len() {
            1 => branches.remove(0),
            _ => Node::Alt(branches),
        })
    }

    fn concat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while self.peek().is_some_and(|c| c != '|' && c != ')') {
            let atom = self.atom()?;
            items.push(self.repeat(atom)?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.remove(0),
            _ => Node::Concat(items),
        })
    }

    fn atom(&mut self) -> Result<Node, String> {
        let c = self.chars[self.at];
        if matches!(c, '*' | '+' | '?') || (c == '{' && self.counted()?.is_some()) {
            return Err(format!("{c} repeats nothing"));
        }
        self.at += 1;
        Ok(match c {
            '(' => {
                let number = if self.eat('?') {
                    if !self.eat(':') {
                        let what: String = self.chars[self.at..].iter().take(1).collect();
                        return Err(format!("(?{what} not supported"));
                    }
                    None
                } else {
                    self.groups += 1;
                    Some(self.groups)
                };
                self.depth += 1;
                if self.depth > MOST_DEPTH {
                    return Err("Too many ( nested".to_string());
                }
                let inner = self.alt()?;
                self.depth -= 1;
                if !self.eat(')') {
                    return Err("( is not closed".to_string());
                }
                Node::Group(Box::new(inner), number)
            }
            '[' => self.class()?,
            '.' => Node::Any,
            '^' => Node::Look(Look::LineStart),
            '$' => Node::Look(Look::LineEnd),
            '\\' => match self.escape()? {
                Escape::Char(c) => Node::Char(c),
                Escape::Item(item) => Node::Class(Class::new(vec![item], false, self.fold)),
                Escape::Look(look) => Node::Look(look),
            },
            c => Node::Char(c),
        })
    }

    /// What follows a `\`, which has been read.
    fn escape(&mut self) -> Result<Escape, String> {
        let Some(c) = self.peek() else {
            return Err("Nothing after \\".to_string());
        };
        self.at += 1;
        Ok(match c {
            'd' => Escape::Item(Item::Digit(true)),
            'D' => Escape::Item(Item::Digit(false)),
            'w' => Escape::Item(Item::Word(true)),
            'W' => Escape::Item(Item::Word(false)),
            's' => Escape::Item(Item::Space(true)),
            'S' => Escape::Item(Item::Space(false)),
            'b' => Escape::Look(Look::WordEdge),
            'B' => Escape::Look(Look::NotWordEdge),
            'n' => Escape::Char('\n'),
            't' => Escape::Char('\t'),
            'r' => Escape::Char('\r'),
            'f' => Escape::Char('\x0C'),
            'v' => Escape::Char('\x0B'),
            '0' => Escape::Char('\0'),
            'x' => Escape::Char(self.numbered(2, "\\x needs 2 digits")?),
            'u' if self.eat('{') => {
                let digits = self.chars[self.at..]
                    .iter()
                    .take_while(|c| c.is_ascii_hexdigit())
                    .count();
                let wrong = "\\u{ } needs digits";
                if !(1..=6).contains(&digits) {
                    return Err(wrong.to_string());
                }
                let c = self.numbered(digits, wrong)?;
                if !self.eat('}') {
                    return Err(wrong.to_string());
                }
                Escape::Char(c)
            }
            'u' => Escape::Char(self.numbered(4, "\\u needs 4 digits")?),
            '1'..='9' => return Err(format!("\\{c} not supported")),
            c if c.is_alphanumeric() => return Err(format!("\\{c} is not known")),
            c => Escape::Char(c),
        })
    }

    /// The character whose number the next `digits` hex digits give.
    fn numbered(&mut self, digits: usize, wrong: &str) -> Result<char, String> {
        let end = self.at + digits;
        let text: Option<String> = self.chars.get(self.at..end).map(|c| c.iter().collect());
        let code = text.and_then(|text| u32::from_str_radix(&text, 16).ok());
        self.at = end;
        code.and_then(char::from_u32).ok_or(wrong.to_string())
    }

    /// What stands between `[`, which has been read, and `]`.
    fn class(&mut self) -> Result<Node, String> {
        let negated = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return Err("[ is not closed".to_string());
            };
            self.at += 1;
            if c == ']' && !first {
                break;
            }
            first = false;
            let lo = match c {
                '\\' => match self.escape()? {
                    Escape::Char(c) => c,
                    Escape::Item(item) => {
                        items.push(item);
                        continue;
                    }
                    Escape::Look(_) => return Err("No \\b inside [ ]".to_string()),
                },
                c => c,
            };
            // `a-z`, unless the `-` is the last thing before the `]`.
            let range =
                self.peek() == Some('-') && self.chars.get(self.at + 1).is_some_and(|&c| c != ']');
            if !range {
                items.push(Item::Range(lo, lo));
                continue;
            }
            self.at += 2;
            let hi = match self.chars[self.at - 1] {
                '\\' => match self.escape()? {
                    Escape::Char(c) => c,
                    Escape::Item(item) => {
                        // `[a-\d]`: an `a`, a `-` and the digits.
                        items.extend([Item::Range(lo, lo), Item::Range('-', '-'), item]);
                        continue;
                    }
                    Escape::Look(_) => return Err("No \\b inside [ ]".to_string()),
                },
                c => c,
            };
            if hi < lo {
                return Err(format!("[{lo}-{hi}] is backwards"));
            }
            items.push(Item::Range(lo, hi));
        }
        Ok(Node::Class(Class::new(items, negated, self.fold)))
    }

    /// The `{3}`, `{2,}` or `{2,5}` that starts here, as the least and
    /// the most and how many characters it is long. None if what starts
    /// here is not one of those: then the `{` is a character like any.
    fn counted(&self) -> Result<Option<(u32, Option<u32>, usize)>, String> {
        let rest = &self.chars[self.at..];
        let number = |from: usize| {
            let digits = rest[from..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            let text: String = rest[from..from + digits].iter().collect();
            // More digits than fit is more than is allowed in any case.
            (digits > 0).then(|| (text.parse::<u32>().unwrap_or(u32::MAX), from + digits))
        };
        let Some((min, after)) = number(1) else {
            return Ok(None);
        };
        let (max, end) = match rest.get(after) {
            Some('}') => (Some(min), after),
            Some(',') => match (number(after + 1), rest.get(after + 1)) {
                (_, Some('}')) => (None, after + 1),
                (Some((max, end)), _) if rest.get(end) == Some(&'}') => (Some(max), end),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        if max.is_some_and(|max| max < min) {
            return Err("{ } is backwards".to_string());
        }
        if min.max(max.unwrap_or(0)) > MOST_REPEATS {
            return Err(format!("{{ }} stops at {MOST_REPEATS}"));
        }
        Ok(Some((min, max, end + 1)))
    }

    /// The `*`, `+`, `?` or `{ }` after `atom`, if there is one.
    fn repeat(&mut self, atom: Node) -> Result<Node, String> {
        let (min, max, len) = match self.peek() {
            Some('*') => (0, None, 1),
            Some('+') => (1, None, 1),
            Some('?') => (0, Some(1), 1),
            Some('{') => match self.counted()? {
                Some(counted) => counted,
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        if matches!(atom, Node::Look(_)) {
            return Err(format!("{} repeats nothing", self.chars[self.at]));
        }
        self.at += len;
        let greedy = !self.eat('?');
        if let Some(c) = self.peek()
            && (matches!(c, '*' | '+' | '?') || (c == '{' && self.counted()?.is_some()))
        {
            return Err(format!("{c} repeats nothing"));
        }
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
            greedy,
        })
    }
}

/// Reads `pattern` into a tree, and says how many numbered groups it has.
fn parse(pattern: &str, fold: bool) -> Result<(Node, usize), String> {
    let mut parser = Parser {
        chars: pattern.chars().collect(),
        at: 0,
        groups: 0,
        depth: 0,
        fold,
    };
    let node = parser.pattern()?;
    Ok((node, parser.groups))
}

/// One step of a pattern's program. The first three take one character
/// of the text and go on with the instruction after them; the others
/// take none.
#[derive(Clone, Copy, Debug)]
enum Inst {
    Char(char),
    /// Any character but a line break.
    Any,
    /// A character of the set with this number.
    Class(u32),
    /// Go on at the first, and if that leads nowhere at the second.
    Split(u32, u32),
    Jmp(u32),
    /// Note where the text has got to: a group starts or ends here.
    Save(u32),
    Look(Look),
    /// The pattern fits.
    Match,
}

struct Compiler {
    insts: Vec<Inst>,
    classes: Vec<Class>,
    fold: bool,
}

impl Compiler {
    fn emit(&mut self, inst: Inst) -> Result<usize, String> {
        if self.insts.len() >= MOST_INSTS {
            return Err("Pattern too long".to_string());
        }
        self.insts.push(inst);
        Ok(self.insts.len() - 1)
    }

    fn here(&self) -> u32 {
        self.insts.len() as u32
    }

    /// A `Split` whose two ways are filled in later: into what follows
    /// it, and to somewhere not yet known.
    fn fork(&mut self) -> Result<usize, String> {
        self.emit(Inst::Split(0, 0))
    }

    /// Fills in the `Split` at `fork`: first into `inside` if `greedy`,
    /// and first on to `out` if not.
    fn join(&mut self, fork: usize, inside: u32, out: u32, greedy: bool) {
        self.insts[fork] = match greedy {
            true => Inst::Split(inside, out),
            false => Inst::Split(out, inside),
        };
    }

    fn node(&mut self, node: &Node) -> Result<(), String> {
        match node {
            Node::Empty => {}
            Node::Char(c) => {
                let c = if self.fold { fold(*c) } else { *c };
                self.emit(Inst::Char(c))?;
            }
            Node::Any => {
                self.emit(Inst::Any)?;
            }
            Node::Class(class) => {
                self.classes.push(class.clone());
                self.emit(Inst::Class(self.classes.len() as u32 - 1))?;
            }
            Node::Look(look) => {
                self.emit(Inst::Look(*look))?;
            }
            Node::Group(inner, number) => {
                if let Some(number) = number {
                    self.emit(Inst::Save(2 * *number as u32))?;
                }
                self.node(inner)?;
                if let Some(number) = number {
                    self.emit(Inst::Save(2 * *number as u32 + 1))?;
                }
            }
            Node::Concat(items) => {
                for item in items {
                    self.node(item)?;
                }
            }
            Node::Alt(branches) => {
                // Each but the last: a fork into it, and at its end a
                // jump past all the others.
                let mut jumps = Vec::new();
                for (index, branch) in branches.iter().enumerate() {
                    if index + 1 == branches.len() {
                        self.node(branch)?;
                        break;
                    }
                    let fork = self.fork()?;
                    self.node(branch)?;
                    jumps.push(self.emit(Inst::Jmp(0))?);
                    self.join(fork, fork as u32 + 1, self.here(), true);
                }
                for jump in jumps {
                    self.insts[jump] = Inst::Jmp(self.here());
                }
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                // As often as it must be there, written out; the last of
                // those is gone round again if there is no limit.
                let plain = match max {
                    None => min.saturating_sub(1),
                    Some(_) => *min,
                };
                for _ in 0..plain {
                    self.node(node)?;
                }
                match max {
                    None if *min == 0 => {
                        let fork = self.fork()?;
                        self.node(node)?;
                        self.emit(Inst::Jmp(fork as u32))?;
                        self.join(fork, fork as u32 + 1, self.here(), *greedy);
                    }
                    None => {
                        let start = self.here();
                        self.node(node)?;
                        let fork = self.fork()?;
                        self.join(fork, start, fork as u32 + 1, *greedy);
                    }
                    Some(max) => {
                        // Each one more that may be there, inside the
                        // one before: all of them fork to the same end.
                        let mut forks = Vec::new();
                        for _ in *min..*max {
                            forks.push(self.fork()?);
                            self.node(node)?;
                        }
                        for fork in forks {
                            self.join(fork, fork as u32 + 1, self.here(), *greedy);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// A pattern made ready to be looked for.
pub struct Regex {
    insts: Vec<Inst>,
    classes: Vec<Class>,
    /// Capitals and small letters are the same.
    fold: bool,
    /// How many numbered groups there are.
    groups: usize,
    /// The bytes a hit can start with. None if a hit can be empty, and
    /// so start anywhere.
    first: Option<Box<[bool; 256]>>,
    /// Every hit starts with the same characters, of which the byte so
    /// far in is this one or that one: the place of a hit is looked for
    /// by that byte.
    probe: Option<(usize, u8, u8)>,
    /// How many bytes those characters are.
    prefix_len: usize,
    /// A hit can only start where a line starts: the pattern has a `^`
    /// before anything else, whichever way it is taken.
    line_start: bool,
}

impl Regex {
    /// Reads `pattern`. With `fold`, capitals and small letters are the
    /// same; with `word`, a hit does not start or end inside a word. A
    /// pattern that cannot be read gives the reason, in a few words.
    pub fn new(pattern: &str, fold: bool, word: bool) -> Result<Regex, String> {
        let (node, groups) = parse(pattern, fold)?;
        let mut compiler = Compiler {
            insts: Vec::new(),
            classes: Vec::new(),
            fold,
        };
        compiler.emit(Inst::Save(0))?;
        if word {
            compiler.emit(Inst::Look(Look::NotInWord))?;
        }
        compiler.node(&node)?;
        if word {
            compiler.emit(Inst::Look(Look::NotInWord))?;
        }
        compiler.emit(Inst::Save(1))?;
        compiler.emit(Inst::Match)?;
        let mut regex = Regex {
            insts: compiler.insts,
            classes: compiler.classes,
            fold,
            groups,
            first: None,
            probe: None,
            prefix_len: 0,
            line_start: false,
        };
        regex.first = regex.first_bytes();
        regex.find_probe();
        regex.line_start = regex.starts_lines();
        Ok(regex)
    }

    /// How many numbered groups the pattern has.
    pub fn groups(&self) -> usize {
        self.groups
    }

    /// The bytes a hit can start with, or None if a hit can be empty.
    fn first_bytes(&self) -> Option<Box<[bool; 256]>> {
        let mut first = Box::new([false; 256]);
        // The bytes that start a character past the first 128.
        let beyond = 0xC0..=0xFF;
        let mut seen = vec![false; self.insts.len()];
        let mut stack = vec![0];
        while let Some(pc) = stack.pop() {
            if std::mem::replace(&mut seen[pc], true) {
                continue;
            }
            match self.insts[pc] {
                Inst::Match => return None,
                Inst::Jmp(to) => stack.push(to as usize),
                Inst::Split(one, other) => stack.extend([one as usize, other as usize]),
                Inst::Save(_) | Inst::Look(_) => stack.push(pc + 1),
                Inst::Char(c) if c.is_ascii() => {
                    first[c as usize] = true;
                    if self.fold {
                        first[c.to_ascii_uppercase() as usize] = true;
                    }
                }
                Inst::Char(_) if self.fold => first[beyond.clone()].fill(true),
                Inst::Char(c) => first[c.encode_utf8(&mut [0; 4]).as_bytes()[0] as usize] = true,
                Inst::Any => {
                    first[..b'\n' as usize].fill(true);
                    first[b'\n' as usize + 1..128].fill(true);
                    first[beyond.clone()].fill(true);
                }
                Inst::Class(index) => {
                    let class = &self.classes[index as usize];
                    for code in 0..128u8 {
                        first[code as usize] |= class.has(code as char);
                    }
                    if class.beyond_ascii() {
                        first[beyond.clone()].fill(true);
                    }
                }
            }
        }
        Some(first)
    }

    /// Whether every way into the pattern goes through a `^` before it
    /// takes any text or fits.
    fn starts_lines(&self) -> bool {
        let mut seen = vec![false; self.insts.len()];
        let mut stack = vec![0];
        while let Some(pc) = stack.pop() {
            if std::mem::replace(&mut seen[pc], true) {
                continue;
            }
            match self.insts[pc] {
                Inst::Look(Look::LineStart) => {}
                Inst::Jmp(to) => stack.push(to as usize),
                Inst::Split(one, other) => stack.extend([one as usize, other as usize]),
                Inst::Save(_) | Inst::Look(_) => stack.push(pc + 1),
                _ => return false,
            }
        }
        true
    }

    /// Finds the characters every hit starts with, and the rarest byte
    /// among them to look for.
    fn find_probe(&mut self) {
        let mut prefix = String::new();
        for inst in &self.insts {
            match inst {
                Inst::Save(_) | Inst::Look(_) => {}
                Inst::Char(c) => prefix.push(*c),
                _ => break,
            }
        }
        self.prefix_len = prefix.len();
        // Without regard to case, a letter past the first 128 can be
        // written with other bytes, though never with more or fewer.
        let rarest = prefix
            .bytes()
            .enumerate()
            .filter(|(_, byte)| !self.fold || byte.is_ascii())
            .min_by_key(|(_, byte)| commonness(*byte));
        self.probe = rarest.map(|(at, byte)| match self.fold {
            true => (at, byte, byte.to_ascii_uppercase()),
            false => (at, byte, byte),
        });
    }

    /// Whether the instruction at `pc`, one that takes a character,
    /// takes `c`; `folded` is `c` as it counts without regard to case.
    #[inline]
    fn takes(&self, pc: usize, c: char, folded: char) -> bool {
        match self.insts[pc] {
            Inst::Char(want) => want == folded,
            Inst::Any => c != '\n',
            Inst::Class(index) => self.classes[index as usize].has(c),
            _ => false,
        }
    }

    #[inline]
    fn folded(&self, c: char) -> char {
        if self.fold { fold(c) } else { c }
    }
}

/// The character that starts at `at` and how many bytes it is long. The
/// text is well formed and `at` is the start of a character; were it not,
/// the byte there would be taken for a character of its own.
#[inline]
fn char_here(hay: &[u8], at: usize) -> Option<(char, usize)> {
    let first = *hay.get(at)?;
    if first < 0x80 {
        return Some((first as char, 1));
    }
    let len = utf8_len(first);
    let whole = hay
        .get(at..at + len)
        .and_then(|bytes| std::str::from_utf8(bytes).ok());
    match whole.and_then(|text| text.chars().next()) {
        Some(c) => Some((c, len)),
        None => Some((char::REPLACEMENT_CHARACTER, 1)),
    }
}

/// How far `Finder::run` is to go.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Only hits that start before this place are looked for.
    pub stop: usize,
    /// No more hits than this.
    pub most: usize,
    /// No more work than a plain search has with this many bytes.
    pub budget: usize,
}

impl Limits {
    /// To the end of the text, however many hits and however long.
    pub const NONE: Limits = Limits {
        stop: usize::MAX,
        most: usize::MAX,
        budget: usize::MAX,
    };
}

/// Why `Finder::run` came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// No hit starts between where it was and where it was to stop.
    End,
    /// It found as many hits as it was to find.
    Most,
    /// It used up its budget; `run` goes on from where it is.
    Spent,
}

/// The machine that runs a pattern's program over a text and finds the
/// hits: the first place the pattern fits, then the first from where that
/// hit ended (or, after an empty hit, from one character on), and so on.
///
/// At each place in the text it holds the instructions that some way of
/// matching has reached, each once, in the order in which Perl would try
/// them: `threads`. For the next character it lets each of them take it
/// or drop out, and adds a new way that starts here, last in line, since
/// one that started earlier comes first. That list is never longer than
/// the program, whatever the text. Two ways that reach the same
/// instruction at the same place can only go on alike, so the second is
/// dropped: that is all there is to `(a+)+b` not taking for ever.
///
/// It can stop anywhere (`Stop::Spent`) and go on later, so a long text
/// is searched a slice at a time.
pub struct Finder {
    /// How much text is copied out of the rope at a time.
    block: usize,
    /// The place in the text it is at.
    pos: usize,
    /// The character before `pos`.
    prev: Option<char>,
    /// `pos` is the start of a character and `prev` is known.
    placed: bool,
    /// The end of the text has been gone over.
    over: bool,
    /// The instructions reached at `pos`, each with where its hit would
    /// start, in order of preference: an earlier start first.
    threads: Vec<(u32, usize)>,
    /// The same with every instruction that takes no text followed up.
    ready: Vec<(u32, usize)>,
    /// For each instruction the round in which it was last reached.
    seen: Vec<u32>,
    round: u32,
    stack: Vec<u32>,
    /// A hit that fits, kept while ways that come before it are open.
    best: Option<(usize, usize)>,
    /// A copy of the text from `base` on.
    buf: Vec<u8>,
    base: usize,
    loaded: bool,
    /// The furthest that the text was read past the start of a hit, or
    /// of what did not become one: an edit further away than this from
    /// where a hit starts cannot have changed it.
    pub reach: usize,
}

impl Finder {
    pub fn new(block: usize) -> Finder {
        Finder {
            block: block.max(8),
            pos: 0,
            prev: None,
            placed: false,
            over: false,
            threads: Vec::new(),
            ready: Vec::new(),
            seen: Vec::new(),
            round: 0,
            stack: Vec::new(),
            best: None,
            buf: Vec::new(),
            base: 0,
            loaded: false,
            reach: 0,
        }
    }

    /// Forgets what it was doing: the next `run` looks for hits that
    /// start at `at` or later. `at` may be any byte of the text.
    pub fn start(&mut self, at: usize) {
        self.go_to(at);
        self.threads.clear();
        self.best = None;
        self.loaded = false;
    }

    fn go_to(&mut self, at: usize) {
        self.pos = at;
        self.placed = false;
        self.over = false;
    }

    /// The place in the text it has got to.
    pub fn at(&self) -> usize {
        self.pos
    }

    /// Before this place every hit has been found: no way of matching
    /// that is still open started earlier.
    pub fn settled(&self) -> usize {
        match (self.threads.first(), self.best) {
            (Some(&(_, start)), _) => start,
            (None, Some((start, _))) => start,
            (None, None) => self.pos,
        }
    }

    /// Makes sure the copy of the text holds the character at `at` and
    /// the one before it.
    fn need(&mut self, text: &Rope, at: usize) {
        self.need_ahead(text, at, 4);
    }

    /// The same, and `ahead` bytes from `at` on, or all there are.
    fn need_ahead(&mut self, text: &Rope, at: usize, ahead: usize) {
        let end = self.base + self.buf.len();
        let held = self.loaded
            && self.base <= at.saturating_sub(4)
            && (at + ahead <= end || end >= text.len());
        if !held {
            self.base = at.saturating_sub(4);
            self.buf.clear();
            let to = at.saturating_add(self.block.max(ahead + 4));
            text.read_bytes(self.base..to, &mut self.buf);
            self.loaded = true;
        }
    }

    /// Moves `pos` on to the start of a character and finds the one
    /// before it.
    fn place(&mut self, text: &Rope) {
        self.need(text, self.pos);
        while self
            .buf
            .get(self.pos - self.base)
            .is_some_and(|byte| byte & 0xC0 == 0x80)
        {
            self.pos += 1;
        }
        self.prev = char_before(&self.buf, self.pos - self.base);
        self.placed = true;
    }

    /// With no way of matching open: moves `pos` on to the next place
    /// where a hit can start, which is before `stop`, or else to `stop`
    /// or the end of the text; or, when there is no such place in the
    /// next `room` bytes, past those, so that a text without any is not
    /// gone through in one go.
    fn skip(&mut self, re: &Regex, text: &Rope, stop: usize, room: usize) {
        let limit = stop.min(text.len()).min(self.pos.saturating_add(room));
        while self.pos < limit {
            if re.line_start {
                // On to where the next line starts, if no line starts here.
                if !self.placed {
                    self.place(text);
                }
                self.need(text, self.pos);
                let at = self.pos - self.base;
                if self.prev.is_some_and(|c| c != '\n') {
                    // (The copy of the text ends where the text does, or
                    // after `pos`.)
                    match self.buf[at..].iter().position(|&byte| byte == b'\n') {
                        Some(by) => {
                            self.pos += by + 1;
                            self.prev = Some('\n');
                        }
                        None => self.go_to(self.base + self.buf.len()),
                    }
                    continue;
                }
            }
            let Some(first) = &re.first else {
                return;
            };
            // With the byte that is looked for, which is some way into
            // the hit that would start here.
            self.need_ahead(text, self.pos, re.probe.map_or(0, |(off, ..)| off) + 4);
            let at = self.pos - self.base;
            let found = match re.probe {
                Some((off, a, b)) => self
                    .buf
                    .get(at + off..)
                    .and_then(|hay| find_either(hay, a, b)),
                None => self.buf[at..].iter().position(|&byte| first[byte as usize]),
            };
            match found {
                // The byte looked for can be part of a longer character.
                Some(by) if first[self.buf[at + by] as usize] => {
                    if by > 0 {
                        self.go_to(self.pos + by);
                    }
                    if by > 0 && re.line_start {
                        continue;
                    }
                    return;
                }
                Some(by) => self.go_to(self.pos + by + 1),
                None => {
                    // Not in this stretch: on to the next, less what a
                    // hit that starts in this one has before that byte.
                    let end = self.base + self.buf.len();
                    let keep = re.probe.map_or(0, |(off, ..)| off);
                    let next = if end >= text.len() {
                        text.len()
                    } else {
                        end.saturating_sub(keep).max(self.pos + 1)
                    };
                    self.go_to(next);
                }
            }
        }
    }

    /// Follows up the instruction at `pc`, reached at `pos` by a way of
    /// matching that started at `start`: through every instruction that
    /// takes no text, to those that take a character or say that the
    /// pattern fits. Those are added to `ready`, unless they are in it.
    #[inline]
    fn follow(&mut self, re: &Regex, pc: u32, start: usize, cur: Option<char>) {
        self.stack.push(pc);
        while let Some(pc) = self.stack.pop() {
            let seen = &mut self.seen[pc as usize];
            if *seen == self.round {
                continue;
            }
            *seen = self.round;
            match re.insts[pc as usize] {
                Inst::Jmp(to) => self.stack.push(to),
                Inst::Split(one, other) => {
                    self.stack.push(other);
                    self.stack.push(one);
                }
                Inst::Save(_) => self.stack.push(pc + 1),
                Inst::Look(look) => {
                    if look.holds(self.prev, cur) {
                        self.stack.push(pc + 1);
                    }
                }
                _ => self.ready.push((pc, start)),
            }
        }
    }

    /// Looks for hits of `re` in `text` from where it is, and adds where
    /// each starts and ends to `starts` and `ends`. It stops when it has
    /// found `most`, when the next hit could only start at `stop` or
    /// later, or when it has used up `budget`, which is counted in bytes
    /// of text as a plain search goes over them; then the next `run`
    /// goes on from there. A hit that starts before `stop` is followed
    /// to its end wherever that is.
    pub fn run(
        &mut self,
        re: &Regex,
        text: &Rope,
        limits: Limits,
        starts: &mut Vec<usize>,
        ends: &mut Vec<usize>,
    ) -> Stop {
        let Limits { stop, most, budget } = limits;
        let len = text.len();
        if self.seen.len() != re.insts.len() {
            self.seen = vec![0; re.insts.len()];
            self.round = 0;
        }
        self.reach = self.reach.max(re.prefix_len);
        let (mut spent, mut found) = (0, 0);
        loop {
            if self.threads.is_empty() {
                if let Some((start, end)) = self.best.take() {
                    starts.push(start);
                    ends.push(end);
                    found += 1;
                    spent += HIT_COST;
                    if end > start {
                        self.go_to(end);
                    } else if start < len {
                        // One character on, so that it is not found again.
                        self.go_to(start + 1);
                    } else {
                        self.over = true;
                    }
                    if found == most {
                        return Stop::Most;
                    }
                }
                if self.over || self.pos >= stop {
                    return Stop::End;
                }
                let from = self.pos;
                self.skip(re, text, stop, budget.saturating_sub(spent));
                spent += self.pos - from;
                if self.pos >= stop || (self.pos >= len && re.first.is_some()) {
                    return Stop::End;
                }
            }
            // Also when no place to start was found within the budget.
            if spent >= budget {
                return Stop::Spent;
            }
            if !self.placed {
                self.place(text);
                spent += START_COST;
            }
            self.need(text, self.pos);
            let at = self.pos - self.base;
            let here = char_here(&self.buf, at);
            let cur = here.map(|(c, _)| c);
            let size = here.map_or(0, |(_, size)| size);
            if let Some(&(_, start)) = self.threads.first() {
                self.reach = self.reach.max(self.pos + size - start);
            }

            // Every instruction that takes no text is followed up, for
            // the ways that are open in their order and then for a new
            // one that starts here, unless a hit has been found already.
            self.round = self.round.wrapping_add(1);
            if self.round == 0 {
                self.seen.fill(0);
                self.round = 1;
            }
            self.ready.clear();
            for index in 0..self.threads.len() {
                let (pc, start) = self.threads[index];
                self.follow(re, pc, start, cur);
            }
            let can_start = match &re.first {
                Some(first) => self.buf.get(at).is_some_and(|&byte| first[byte as usize]),
                None => true,
            };
            if self.best.is_none() && self.pos < stop && can_start {
                self.follow(re, 0, self.pos, cur);
            }
            spent += PLACE_COST + THREAD_COST * self.ready.len();

            // Each takes the character, or drops out. One that says the
            // pattern fits is the hit unless one before it in line goes
            // on to fit too; those after it are dropped.
            self.threads.clear();
            let folded = cur.map(|c| re.folded(c));
            for &(pc, start) in &self.ready {
                if let Inst::Match = re.insts[pc as usize] {
                    self.best = Some((start, self.pos));
                    break;
                }
                if let (Some(c), Some(folded)) = (cur, folded)
                    && re.takes(pc as usize, c, folded)
                {
                    self.threads.push((pc + 1, start));
                }
            }
            match cur {
                Some(_) => {
                    self.prev = cur;
                    self.pos += size;
                }
                None => self.over = true,
            }
        }
    }
}

/// Finds what each group of a pattern took of a hit.
///
/// It runs the pattern's program over the hit alone, from its start to
/// its end, as `Finder` does but with every way of matching carrying
/// where its groups start and end. The way that comes first among those
/// that fit at the end of the hit is the one that made the hit.
#[derive(Default)]
pub struct Groups {
    buf: Vec<u8>,
    /// The instructions reached at the place it is at, in order, and at
    /// the place after it.
    now: Vec<u32>,
    next: Vec<u32>,
    /// For each of those, in the same order, where its groups are.
    now_slots: Vec<usize>,
    next_slots: Vec<usize>,
    /// The groups of the way being followed up.
    slots: Vec<usize>,
    seen: Vec<u32>,
    round: u32,
    stack: Vec<Frame>,
    /// What was found: for the whole hit and for each group where it
    /// starts and where it ends, or `NOWHERE`.
    found: Vec<usize>,
}

enum Frame {
    Go(u32),
    /// Puts back what a group was before a way that was followed up.
    Restore(u32, usize),
}

impl Groups {
    /// Follows up the instruction at `pc`, reached at `pos` with groups
    /// as in `slots`, and adds those that take a character or say that
    /// the pattern fits to `next`, each with its groups.
    fn follow(&mut self, re: &Regex, pc: u32, pos: usize, around: (Option<char>, Option<char>)) {
        self.stack.push(Frame::Go(pc));
        while let Some(frame) = self.stack.pop() {
            let pc = match frame {
                Frame::Go(pc) => pc,
                Frame::Restore(slot, was) => {
                    self.slots[slot as usize] = was;
                    continue;
                }
            };
            if std::mem::replace(&mut self.seen[pc as usize], self.round) == self.round {
                continue;
            }
            match re.insts[pc as usize] {
                Inst::Jmp(to) => self.stack.push(Frame::Go(to)),
                Inst::Split(one, other) => {
                    self.stack.push(Frame::Go(other));
                    self.stack.push(Frame::Go(one));
                }
                Inst::Save(slot) => {
                    let was = std::mem::replace(&mut self.slots[slot as usize], pos);
                    self.stack.push(Frame::Restore(slot, was));
                    self.stack.push(Frame::Go(pc + 1));
                }
                Inst::Look(look) => {
                    if look.holds(around.0, around.1) {
                        self.stack.push(Frame::Go(pc + 1));
                    }
                }
                _ => {
                    self.next.push(pc);
                    self.next_slots.extend_from_slice(&self.slots);
                }
            }
        }
    }

    fn new_round(&mut self) {
        self.round = self.round.wrapping_add(1);
        if self.round == 0 {
            self.seen.fill(0);
            self.round = 1;
        }
    }

    /// Where the groups of `re` are in `hit`, which is a hit of `re` in
    /// `text`: two places for the whole hit, then two for each numbered
    /// group, `NOWHERE` for one the hit was made without.
    pub fn of(&mut self, re: &Regex, text: &Rope, hit: Range<usize>) -> &[usize] {
        let count = 2 * (re.groups + 1);
        self.found.clear();
        self.found.resize(count, NOWHERE);
        (self.found[0], self.found[1]) = (hit.start, hit.end);
        if self.seen.len() != re.insts.len() {
            self.seen = vec![0; re.insts.len()];
            self.round = 0;
        }
        // The hit with a character either side.
        let base = hit.start.saturating_sub(4);
        self.buf.clear();
        text.read_bytes(base..hit.end + 4, &mut self.buf);
        let mut pos = hit.start;
        let mut prev = char_before(&self.buf, pos - base);
        let mut cur = char_here(&self.buf, pos - base);
        self.slots.clear();
        self.slots.resize(count, NOWHERE);
        self.next.clear();
        self.next_slots.clear();
        self.new_round();
        self.follow(re, 0, pos, (prev, cur.map(|(c, _)| c)));
        loop {
            std::mem::swap(&mut self.now, &mut self.next);
            std::mem::swap(&mut self.now_slots, &mut self.next_slots);
            self.next.clear();
            self.next_slots.clear();
            if pos >= hit.end {
                // The first in line that fits here made the hit.
                let fits = |pc: &u32| matches!(re.insts[*pc as usize], Inst::Match);
                if let Some(index) = self.now.iter().position(fits) {
                    let slots = &self.now_slots[index * count..(index + 1) * count];
                    self.found.copy_from_slice(slots);
                }
                return &self.found;
            }
            let Some((c, size)) = cur else {
                return &self.found;
            };
            let folded = re.folded(c);
            pos += size;
            prev = Some(c);
            cur = char_here(&self.buf, pos - base);
            self.new_round();
            for index in 0..self.now.len() {
                let pc = self.now[index];
                if re.takes(pc as usize, c, folded) {
                    self.slots
                        .copy_from_slice(&self.now_slots[index * count..(index + 1) * count]);
                    self.follow(re, pc + 1, pos, (prev, cur.map(|(c, _)| c)));
                }
            }
            if self.next.is_empty() {
                return &self.found;
            }
        }
    }
}

/// `text` as a pattern that finds just that text: with a `\` before
/// every sign that would stand for something else.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.*+?()[]{}|^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A piece of what a hit is replaced with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// What the group with this number took; 0 is the whole hit.
    Group(usize),
}

/// Reads what a hit of a pattern with `groups` numbered groups is to be
/// replaced with: `$1` to `$99` stand for what a group took, `$0` and
/// `$&` for the whole hit, `$$` for a `$`, `\n` for a line break, `\t`
/// for a tab and `\\` for a `\`. A `$` with the number of a group that
/// is not there, and anything else, stands for itself.
pub fn template(text: &str, groups: usize) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut plain = String::new();
    let chars: Vec<char> = text.chars().collect();
    let digit = |at: usize| {
        chars
            .get(at)
            .and_then(|c| c.to_digit(10))
            .map(|d| d as usize)
    };
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        at += 1;
        let next = chars.get(at).copied();
        // The group named here, and how many characters name it.
        let group = match (c, next) {
            ('$', Some('&')) => Some((0, 1)),
            ('$', Some('0'..='9')) => {
                let one = digit(at).unwrap_or(0);
                match digit(at + 1).map(|two| one * 10 + two) {
                    Some(both) if (1..=groups).contains(&both) => Some((both, 2)),
                    _ if one <= groups => Some((one, 1)),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some((number, len)) = group {
            if !plain.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut plain)));
            }
            parts.push(Part::Group(number));
            at += len;
            continue;
        }
        let stands_for = match (c, next) {
            ('$', Some('$')) => Some('$'),
            ('\\', Some('n')) => Some('\n'),
            ('\\', Some('t')) => Some('\t'),
            ('\\', Some('\\')) => Some('\\'),
            ('\\', Some('$')) => Some('$'),
            _ => None,
        };
        match stands_for {
            Some(c) => {
                plain.push(c);
                at += 1;
            }
            None => plain.push(c),
        }
    }
    if !plain.is_empty() {
        parts.push(Part::Text(plain));
    }
    parts
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::rope::tests::Rng;

    /// The hits of `re` in `text`, found by the machine in slices of any
    /// size, with the text copied out a little at a time.
    fn run(re: &Regex, text: &str, rng: &mut Rng) -> Vec<Range<usize>> {
        let rope = Rope::from_text(text);
        let mut finder = Finder::new(1 + rng.below(40));
        finder.start(0);
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        loop {
            let (most, budget) = (1 + rng.below(4), 1 + rng.below(200));
            let limits = Limits {
                most,
                budget,
                ..Limits::NONE
            };
            let stop = finder.run(re, &rope, limits, &mut starts, &mut ends);
            assert!(finder.settled() <= text.len() + 1);
            if stop == Stop::End {
                break;
            }
        }
        starts
            .into_iter()
            .zip(ends)
            .map(|(start, end)| start..end)
            .collect()
    }

    /// The hits of `pattern` in `text`, with capitals and small letters
    /// told apart, as text.
    fn found<'a>(pattern: &str, text: &'a str) -> Vec<&'a str> {
        found_with(pattern, text, false, false)
    }

    fn found_with<'a>(pattern: &str, text: &'a str, fold: bool, word: bool) -> Vec<&'a str> {
        let re = Regex::new(pattern, fold, word).unwrap();
        let hits = run(&re, text, &mut Rng(77));
        let slow: Vec<Range<usize>> = slow_groups(&re, text)
            .unwrap()
            .iter()
            .map(|slots| slots[0]..slots[1])
            .collect();
        assert_eq!(hits, slow, "{pattern:?} in {text:?}");
        hits.into_iter().map(|hit| &text[hit]).collect()
    }

    /// Where the hits of `pattern` in `text` start.
    fn places(pattern: &str, text: &str) -> Vec<usize> {
        let re = Regex::new(pattern, false, false).unwrap();
        run(&re, text, &mut Rng(78))
            .into_iter()
            .map(|hit| hit.start)
            .collect()
    }

    /// What the groups of `pattern` took of each of its hits in `text`.
    fn groups<'a>(pattern: &str, text: &'a str) -> Vec<Vec<Option<&'a str>>> {
        let re = Regex::new(pattern, false, false).unwrap();
        let rope = Rope::from_text(text);
        let mut groups = Groups::default();
        run(&re, text, &mut Rng(79))
            .into_iter()
            .map(|hit| {
                let found = groups.of(&re, &rope, hit.clone());
                assert_eq!((found[0], found[1]), (hit.start, hit.end));
                found[2..]
                    .chunks(2)
                    .map(|ends| (ends[0] != NOWHERE).then(|| &text[ends[0]..ends[1]]))
                    .collect()
            })
            .collect()
    }

    fn error(pattern: &str) -> String {
        Regex::new(pattern, false, false).err().unwrap_or_default()
    }

    /// The hits of a pattern found the slow way: at every place in the
    /// text in turn, each way the program can go is tried one after the
    /// other, going back in the text after each that fails, as Perl does.
    /// A way that comes back to an instruction it is already at, without
    /// having taken any text, is given up. With nothing in common with
    /// `Finder` and `Groups` but the program. None if it takes too long.
    struct Slow<'a> {
        re: &'a Regex,
        chars: Vec<(usize, char)>,
        len: usize,
        /// The instructions the way being tried went through at the
        /// place in the text it is at now and at those before it.
        path: Vec<(u32, usize)>,
        slots: Vec<usize>,
        steps: usize,
    }

    impl Slow<'_> {
        /// More steps than this from one place in the text, or a
        /// hundred times as many in all, is too long.
        const MOST_STEPS: usize = 30_000;

        fn place(&self, index: usize) -> usize {
            self.chars.get(index).map_or(self.len, |&(at, _)| at)
        }

        fn go(&mut self, pc: u32, index: usize) -> bool {
            self.steps += 1;
            if self.steps > Slow::MOST_STEPS || self.path.contains(&(pc, index)) {
                return false;
            }
            self.path.push((pc, index));
            let cur = self.chars.get(index).map(|&(_, c)| c);
            let prev = index.checked_sub(1).map(|before| self.chars[before].1);
            let fits = match self.re.insts[pc as usize] {
                Inst::Match => true,
                Inst::Jmp(to) => self.go(to, index),
                Inst::Split(one, other) => self.go(one, index) || self.go(other, index),
                Inst::Save(slot) => {
                    let place = self.place(index);
                    let was = std::mem::replace(&mut self.slots[slot as usize], place);
                    let fits = self.go(pc + 1, index);
                    if !fits {
                        self.slots[slot as usize] = was;
                    }
                    fits
                }
                Inst::Look(look) => look.holds(prev, cur) && self.go(pc + 1, index),
                _ => {
                    cur.is_some_and(|c| self.re.takes(pc as usize, c, self.re.folded(c)))
                        && self.go(pc + 1, index + 1)
                }
            };
            self.path.pop();
            fits
        }
    }

    /// For each hit of `pattern` in `text`, where it and its groups start
    /// and end, found the slow way; for the tests of the search as well.
    /// None if that took too long to find out.
    pub fn slowly(pattern: &str, fold: bool, word: bool, text: &str) -> Option<Vec<Vec<usize>>> {
        slow_groups(&Regex::new(pattern, fold, word).unwrap(), text)
    }

    fn slow_groups(re: &Regex, text: &str) -> Option<Vec<Vec<usize>>> {
        let mut slow = Slow {
            re,
            chars: text.char_indices().collect(),
            len: text.len(),
            path: Vec::new(),
            slots: Vec::new(),
            steps: 0,
        };
        let mut hits = Vec::new();
        let mut index = 0;
        let mut steps = 0;
        while index <= slow.chars.len() {
            slow.slots = vec![NOWHERE; 2 * (re.groups + 1)];
            slow.path.clear();
            slow.steps = 0;
            let fits = slow.go(0, index);
            steps += slow.steps;
            if slow.steps > Slow::MOST_STEPS || steps > 100 * Slow::MOST_STEPS {
                return None;
            }
            if !fits {
                index += 1;
                continue;
            }
            let end = slow.slots[1];
            hits.push(slow.slots.clone());
            index = match end > slow.place(index) {
                true => slow.chars.partition_point(|&(at, _)| at < end),
                false => index + 1,
            };
        }
        Some(hits)
    }

    #[test]
    fn characters_sets_and_repeats() {
        assert_eq!(found("a+", "caaab aa"), ["aaa", "aa"]);
        assert_eq!(found("colou?r", "color colour colr"), ["color", "colour"]);
        assert_eq!(found("[A-Z][a-z]+", "Hello World foo"), ["Hello", "World"]);
        assert_eq!(found("\\d{2,3}", "1 12 123 1234"), ["12", "123", "123"]);
        assert_eq!(found("a{2}", "aaaaa"), ["aa", "aa"]);
        assert_eq!(found("a{2,}", "a aa aaaaa"), ["aa", "aaaaa"]);
        assert_eq!(found("a{0}b", "aab"), ["b"]);
        assert_eq!(found("x{1,2}y", "xxxy xy y"), ["xxy", "xy"]);
        assert_eq!(found(".+", "ab\ncd\n"), ["ab", "cd"]);
        assert_eq!(found("[^\\n]+", "ab\ncd"), ["ab", "cd"]);
        assert_eq!(found("[^a-c]+", "abcdefcba"), ["def"]);
        assert_eq!(found("\\s+", "a \t\n b"), [" \t\n "]);
        assert_eq!(found("\\S+", "ab  cd"), ["ab", "cd"]);
        assert_eq!(
            found("\\w+", "let sub_total = été2;"),
            ["let", "sub_total", "été2"]
        );
        assert_eq!(found("\\W+", "a, b"), [", "]);
        assert_eq!(found("\\D+", "a1b22c"), ["a", "b", "c"]);
        // Digits are the ten of ASCII; letters are those of any alphabet.
        assert_eq!(found("\\d+", "١٢ 12"), ["12"]);
        assert_eq!(found("[\\d.-]+", "1.5-2 x"), ["1.5-2"]);
        assert_eq!(found("[a-]+", "a-b-a"), ["a-", "-a"]);
        assert_eq!(found("[]a]+", "]a]b"), ["]a]"]);
        assert_eq!(found("[^]a]+", "]ab]"), ["b"]);
        assert_eq!(found("[a\\]]+", "]a]b"), ["]a]"]);
        assert_eq!(found("[\\w-]+", "a-b c"), ["a-b", "c"]);
        assert_eq!(found("[a-\\d]+", "a-1 b"), ["a-1"]);
        // A character is taken whole, whatever its length in bytes.
        assert_eq!(found("é+", "ééé e"), ["ééé"]);
        assert_eq!(found(".", "é𝄞"), ["é", "𝄞"]);
        assert_eq!(found("[а-я]+", "да нет yes"), ["да", "нет"]);
        assert_eq!(found("[^a]", "a𝄞"), ["𝄞"]);
        // Signs as themselves, and characters by their numbers.
        assert_eq!(found("\\(\\w\\)\\.\\*\\\\", "f(x).*\\"), ["(x).*\\"]);
        assert_eq!(found("\\x41\\u00e9\\u{1D11E}\\t", "Aé𝄞\t"), ["Aé𝄞\t"]);
        assert_eq!(found("a\\nb", "a\nb"), ["a\nb"]);
        // A `{` that is no count is a `{`.
        assert_eq!(found("a{,2}", "a{,2}"), ["a{,2}"]);
        assert_eq!(found("{\\w+}", "f {x} {}"), ["{x}"]);
        assert_eq!(found("a{1,x", "a{1,x"), ["a{1,x"]);
    }

    #[test]
    fn groups_and_alternatives_take_the_first_way_that_fits() {
        assert_eq!(found("a|ab", "ab"), ["a"]);
        assert_eq!(found("ab|a", "ab a"), ["ab", "a"]);
        assert_eq!(found("(?:ab)+", "ababab ab"), ["ababab", "ab"]);
        assert_eq!(found("gr(a|e)y", "gray grey groy"), ["gray", "grey"]);
        assert_eq!(found("a(|b)c", "ac abc"), ["ac", "abc"]);
        assert_eq!(
            found("one|two|three", "three two one"),
            ["three", "two", "one"]
        );
        assert_eq!(found("|a", "a"), ["", ""]);
        assert_eq!(found("(a|ab)(c|bcd)(d*)", "abcd"), ["abcd"]);
        assert_eq!(
            groups("(a|ab)(c|bcd)(d*)", "abcd"),
            [[Some("a"), Some("bcd"), Some("")]]
        );
        assert_eq!(
            groups("fn (\\w+)\\((.*?)\\)", "fn add(a, b) fn f()"),
            [[Some("add"), Some("a, b")], [Some("f"), Some("")]]
        );
        // A group the hit was made without took nothing.
        assert_eq!(
            groups("(a)|(b)", "ab"),
            [[Some("a"), None], [None, Some("b")]]
        );
        assert_eq!(groups("(a)?b", "b ab"), [[None], [Some("a")]]);
        // One that went round more than once has what it took last.
        assert_eq!(groups("(\\w)+", "abc"), [[Some("c")]]);
        assert_eq!(groups("(a|b){2}", "ab"), [[Some("b")]]);
        assert_eq!(groups("((a)|b)+", "ab"), [[Some("b"), Some("a")]]);
        // Groups count from the left by where they open.
        assert_eq!(
            groups("((a)(?:x)(b))(c)", "axbc"),
            [[Some("axb"), Some("a"), Some("b"), Some("c")]]
        );
        assert_eq!(
            groups("(\\d+)-(\\d+)", "10-20, 3-4"),
            [[Some("10"), Some("20")], [Some("3"), Some("4")]]
        );
    }

    #[test]
    fn repeats_are_greedy_unless_asked_to_be_lazy() {
        assert_eq!(found("a.*b", "axxbxxb\nab"), ["axxbxxb", "ab"]);
        assert_eq!(found("a.*?b", "axxbxxb\nab"), ["axxb", "ab"]);
        assert_eq!(found("a+?", "aaa"), ["a", "a", "a"]);
        assert_eq!(found("a*?b", "aab"), ["aab"]);
        assert_eq!(found("a??b", "ab b"), ["ab", "b"]);
        assert_eq!(found("a{2,3}", "aaaa"), ["aaa"]);
        assert_eq!(found("a{2,3}?", "aaaa"), ["aa", "aa"]);
        assert_eq!(found("a{2,}?", "aaaa"), ["aa", "aa"]);
        assert_eq!(
            found("\"[^\"]*\"", "say \"a\" and \"b c\""),
            ["\"a\"", "\"b c\""]
        );
        assert_eq!(found("<.+?>", "<a><bc>"), ["<a>", "<bc>"]);
        assert_eq!(groups("(a+)(a*)", "aaa"), [[Some("aaa"), Some("")]]);
        assert_eq!(groups("(a+?)(a*)", "aaa"), [[Some("a"), Some("aa")]]);
        assert_eq!(groups("(a*)(a+)", "aaa"), [[Some("aa"), Some("a")]]);
    }

    #[test]
    fn hits_without_text_are_found_once_each() {
        assert_eq!(found("a*", "baaac"), ["", "aaa", "", ""]);
        assert_eq!(places("a*", "baaac"), [0, 1, 4, 5]);
        assert_eq!(found("x*", ""), [""]);
        assert_eq!(places("^", "a\nb\n"), [0, 2, 4]);
        assert_eq!(places("$", "a\nb\n"), [1, 3, 4]);
        assert_eq!(places("^$", "a\n\nb\n"), [2, 5]);
        assert_eq!(places("\\b", "ab cd"), [0, 2, 3, 5]);
        assert_eq!(places("\\B", "ab é"), [1]);
        // One character on after each, also where that is a long one.
        assert_eq!(places("", "aé𝄞"), [0, 1, 3, 7]);
        // A repeat that has gone round without taking anything stops.
        assert_eq!(found("(a*)*", "aa b"), ["aa", "", "", ""]);
        assert_eq!(found("(a*)+", "aa"), ["aa", ""]);
        assert_eq!(found("(|a)*", "aa"), ["aa", ""]);
        assert_eq!(found("(a|)+b", "aab b"), ["aab", "b"]);
        assert_eq!(found("()*", "a"), ["", ""]);
        assert_eq!(found("(?:^)*a", "a"), ["a"]);
        assert_eq!(groups("(a*)*", "aa"), [[Some("aa")], [None]]);
    }

    #[test]
    fn lines_and_words_have_ends() {
        assert_eq!(found("^\\w+", "one two\nthree four"), ["one", "three"]);
        assert_eq!(found("\\w+$", "one two\nthree four"), ["two", "four"]);
        assert_eq!(found("^.*$", "ab\n\ncd"), ["ab", "", "cd"]);
        assert_eq!(found("a$\\n^b", "a\nb"), ["a\nb"]);
        assert_eq!(
            places("\\bfoo\\b", "foo food a.foo foo_ (foo)"),
            [0, 11, 21]
        );
        assert_eq!(places("\\Boo", "foo oo"), [1]);
        assert_eq!(found("\\b\\w", "ab cd"), ["a", "c"]);
        assert_eq!(found("\\w\\b", "ab cd"), ["b", "d"]);
        // \b sees letters of any alphabet.
        assert_eq!(found("\\bé\\b", "é été é"), ["é", "é"]);
    }

    #[test]
    fn case_can_be_left_open_and_hits_kept_to_whole_words() {
        assert_eq!(
            found_with("total", "Total TOTAL total", true, false).len(),
            3
        );
        assert_eq!(found_with("TOTAL", "Total total", true, false).len(), 2);
        assert_eq!(found_with("[a-c]+", "AbC d", true, false), ["AbC"]);
        assert_eq!(found_with("[A-C]+", "abc D", true, false), ["abc"]);
        assert_eq!(found_with("[^a]", "Ab", true, false), ["b"]);
        assert_eq!(found_with("été|я+", "ÉTÉ Яя", true, false), ["ÉTÉ", "Яя"]);
        assert_eq!(found_with("[а-я]+", "Да", true, false), ["Да"]);
        assert_eq!(found_with("\\w+", "Ab", true, false), ["Ab"]);
        assert_eq!(found_with("x(a|B)", "XA xb", true, false), ["XA", "xb"]);
        // As with text, a letter is another only if it is as long.
        assert_eq!(found_with("k", "k K \u{212A}", true, false), ["k", "K"]);
        // Whole words: no word goes on at either end of the hit.
        assert_eq!(found_with("a+", "aa baab a_a a", false, true), ["aa", "a"]);
        assert_eq!(
            found_with("\\w+\\(", "f(x) gg(y)", false, true),
            ["f(", "gg("]
        );
        assert_eq!(found_with("\\.len", "a.len b.lens", false, true), [".len"]);
        assert_eq!(
            found_with("t\\w*", "total ttl", true, true),
            ["total", "ttl"]
        );
        assert_eq!(found_with("id", "Id idle ID", true, true), ["Id", "ID"]);
    }

    #[test]
    fn what_cannot_be_read_is_said_in_a_few_words() {
        for (pattern, why) in [
            ("(", "( is not closed"),
            ("a(b", "( is not closed"),
            ("(a|b", "( is not closed"),
            (")", ") without a ("),
            ("a)b", ") without a ("),
            ("(a))", ") without a ("),
            ("[a", "[ is not closed"),
            ("[", "[ is not closed"),
            ("[]", "[ is not closed"),
            ("[^", "[ is not closed"),
            ("a[b-", "[ is not closed"),
            ("*a", "* repeats nothing"),
            ("+", "+ repeats nothing"),
            ("a|?", "? repeats nothing"),
            ("(*)", "* repeats nothing"),
            ("a**", "* repeats nothing"),
            ("a+??", "? repeats nothing"),
            ("a{2}{3}", "{ repeats nothing"),
            ("^*", "* repeats nothing"),
            ("\\b+", "+ repeats nothing"),
            ("{2}", "{ repeats nothing"),
            ("a{3,1}", "{ } is backwards"),
            ("a{2000}", "{ } stops at 1000"),
            ("a{1,99999999999}", "{ } stops at 1000"),
            ("\\", "Nothing after \\"),
            ("ab\\", "Nothing after \\"),
            ("[\\", "Nothing after \\"),
            ("(a)\\1", "\\1 not supported"),
            ("(?=a)", "(?= not supported"),
            ("(?!a)", "(?! not supported"),
            ("(?<n>a)", "(?< not supported"),
            ("(?i)a", "(?i not supported"),
            ("(?", "(? not supported"),
            ("[z-a]", "[z-a] is backwards"),
            ("\\q", "\\q is not known"),
            ("[\\p]", "\\p is not known"),
            ("[\\b]", "No \\b inside [ ]"),
            ("\\xZZ", "\\x needs 2 digits"),
            ("\\x4", "\\x needs 2 digits"),
            ("\\u12", "\\u needs 4 digits"),
            ("\\u{}", "\\u{ } needs digits"),
            ("\\u{110000}", "\\u{ } needs digits"),
            ("\\u{41", "\\u{ } needs digits"),
            ("\\uD800", "\\u needs 4 digits"),
            ("(a{1000}){1000}", "Pattern too long"),
            ("((a{9}){9}){9}{9}", "{ repeats nothing"),
            ("(((a{30}){30}){30})", "Pattern too long"),
        ] {
            assert_eq!(error(pattern), why, "{pattern:?}");
            // Each fits where the find bar has its count.
            assert!(why.len() <= 18, "{why}");
        }
        // As deep as anyone writes groups, and no deeper.
        let deep = |depth: usize| "(".repeat(depth) + "a" + &")".repeat(depth);
        assert_eq!(error(&deep(MOST_DEPTH)), "");
        assert_eq!(error(&deep(MOST_DEPTH + 1)), "Too many ( nested");
        assert_eq!(error(&"(".repeat(100_000)), "Too many ( nested");
        assert_eq!(error(&"a".repeat(MOST_INSTS)), "Pattern too long");
        assert_eq!(error(&"a".repeat(MOST_INSTS - 3)), "");
        assert_eq!(error(&"a?".repeat(3000)), "");
        // Nothing that can be typed makes it fall over.
        let mut rng = Rng(5);
        let signs: Vec<char> = "ab(){}[]|*+?.^$\\-,019dwsbnxué ".chars().collect();
        for _ in 0..20_000 {
            let pattern: String = (0..rng.below(12))
                .map(|_| signs[rng.below(signs.len())])
                .collect();
            if let Ok(re) = Regex::new(&pattern, rng.below(2) == 0, rng.below(2) == 0) {
                run(&re, "ab a\n(b) 1é", &mut rng);
            }
        }
    }

    fn random_pattern(rng: &mut Rng, depth: usize) -> String {
        const ATOMS: [&str; 20] = [
            "a", "a", "b", "b", "c", ".", "[ab]", "[^a]", "\\w", "\\s", "é", "\\n", "A", "[a-c]",
            " ", "\\b", "^", "$", "\\B", "",
        ];
        const REPEATS: [&str; 16] = [
            "", "", "", "", "", "*", "+", "?", "*?", "+?", "??", "{2}", "{1,2}", "{2,}", "{0,2}?",
            "{1,}?",
        ];
        let mut out = String::new();
        for branch in 0..1 + rng.below(4) / 3 {
            if branch > 0 {
                out.push('|');
            }
            for _ in 0..rng.below(4) {
                let atom = match rng.below(5) {
                    0 if depth > 0 => {
                        let open = if rng.below(3) == 0 { "(?:" } else { "(" };
                        format!("{open}{})", random_pattern(rng, depth - 1))
                    }
                    _ => ATOMS[rng.below(ATOMS.len())].to_string(),
                };
                let repeats = !matches!(atom.as_str(), "\\b" | "^" | "$" | "\\B" | "");
                out.push_str(&atom);
                if repeats {
                    out.push_str(REPEATS[rng.below(REPEATS.len())]);
                }
            }
        }
        out
    }

    pub fn random_text(rng: &mut Rng, pieces: usize) -> String {
        const PIECES: [&str; 12] = [
            "a", "a", "b", "c", " ", "\n", "é", "A", "ab", "_", "aa", "B",
        ];
        (0..pieces)
            .map(|_| PIECES[rng.below(PIECES.len())])
            .collect()
    }

    /// A pattern that can be read, of the kinds the tests are made with.
    pub fn random_regex(rng: &mut Rng) -> String {
        loop {
            let pattern = random_pattern(rng, 2);
            if !pattern.is_empty() && Regex::new(&pattern, false, false).is_ok() {
                return pattern;
            }
        }
    }

    #[test]
    fn the_machine_finds_what_trying_every_way_finds() {
        let mut compared = 0;
        for seed in 1..=4000u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let pattern = random_regex(&mut rng);
            let (fold, word) = (rng.below(3) == 0, rng.below(4) == 0);
            let re = Regex::new(&pattern, fold, word).unwrap();
            let pieces = rng.below(14);
            let text = random_text(&mut rng, pieces);
            let Some(slow) = slow_groups(&re, &text) else {
                continue;
            };
            compared += 1;
            let hits = run(&re, &text, &mut rng);
            let want: Vec<Range<usize>> = slow.iter().map(|slots| slots[0]..slots[1]).collect();
            assert_eq!(hits, want, "seed {seed}: {pattern:?} in {text:?}");
            let rope = Rope::from_text(&text);
            let mut groups = Groups::default();
            for (hit, slots) in hits.iter().zip(&slow) {
                assert_eq!(
                    groups.of(&re, &rope, hit.clone()),
                    slots,
                    "seed {seed}: {pattern:?} in {text:?} at {hit:?}"
                );
            }
            // From any place on, the hits are those that a search from
            // there finds: the ones from the first that starts there.
            let from = rng.below(text.len() + 1);
            let mut finder = Finder::new(8);
            finder.start(from);
            let (mut starts, mut ends) = (Vec::new(), Vec::new());
            let stop = (from + rng.below(6)).min(text.len() + 1);
            let limits = Limits {
                stop,
                ..Limits::NONE
            };
            finder.run(&re, &rope, limits, &mut starts, &mut ends);
            let mut at = from;
            while !text.is_char_boundary(at) {
                at += 1;
            }
            let tail = slow_groups(&re, &text[at..]);
            let prev = text[..at].chars().next_back();
            // Only where what stands before `at` makes no difference.
            if let Some(tail) = tail
                && prev.is_none_or(|c| c == '\n')
            {
                let want: Vec<usize> = tail
                    .iter()
                    .map(|slots| slots[0] + at)
                    .filter(|&start| start < stop)
                    .collect();
                assert_eq!(
                    starts, want,
                    "seed {seed}: {pattern:?} in {text:?} from {from}"
                );
            }
        }
        assert!(compared > 3500, "{compared}");
    }

    #[test]
    fn hits_that_all_start_alike_are_found_by_one_byte_of_that_start() {
        let mut compared = 0;
        for seed in 1..=3000u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            // What every hit starts with, then anything.
            const START: [&str; 7] = ["a", "b", "_", "é", "A", " ", "я"];
            let start: String = (0..2 + rng.below(9))
                .map(|_| START[rng.below(START.len())])
                .collect();
            let pattern = format!("{start}(?:{})", random_pattern(&mut rng, 1));
            let fold = rng.below(2) == 0;
            let Ok(re) = Regex::new(&pattern, fold, rng.below(5) == 0) else {
                continue;
            };
            assert!(re.prefix_len >= start.len());
            // Without regard to case only an ASCII byte is looked for.
            assert!(re.probe.is_some() || (fold && !start.contains(|c: char| c.is_ascii())));
            // A text that has that start in it here and there, whole
            // and in part, also in the other case.
            let mut text = String::new();
            for _ in 0..rng.below(30) {
                match rng.below(4) {
                    0 => text.push_str(&start),
                    1 => text.push_str(&start[..start.floor_char_boundary(rng.below(start.len()))]),
                    2 if fold => text.push_str(&start.to_uppercase()),
                    _ => text.push_str(&random_text(&mut rng, 3)),
                }
            }
            let Some(slow) = slow_groups(&re, &text) else {
                continue;
            };
            compared += 1;
            let want: Vec<Range<usize>> = slow.iter().map(|slots| slots[0]..slots[1]).collect();
            assert_eq!(
                run(&re, &text, &mut rng),
                want,
                "seed {seed}: {pattern:?} in {text:?}"
            );
        }
        assert!(compared > 2500, "{compared}");
    }

    /// How much work the machine has with `pattern` over `text`, in the
    /// units of its budget.
    fn work(pattern: &str, text: &str) -> usize {
        let re = Regex::new(pattern, false, false).unwrap();
        let rope = Rope::from_text(text);
        let mut finder = Finder::new(64 * 1024);
        finder.start(0);
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        let mut slices = 0;
        let limits = Limits {
            budget: 1000,
            ..Limits::NONE
        };
        while finder.run(&re, &rope, limits, &mut starts, &mut ends) != Stop::End {
            slices += 1;
        }
        slices * 1000
    }

    #[test]
    fn patterns_that_bring_others_to_a_halt_take_time_in_step_with_the_text() {
        // Each of these makes an engine that tries one way after the
        // other take twice as long for every `a` more, or the square of
        // the length. Here twice the text is twice the work.
        for pattern in [
            "(a+)+b",
            "(a*)*b",
            "(a|aa)+b",
            "(a|a?)+b",
            "(.*a){8}b",
            "a*a*a*a*a*b",
            "(?:a+)+$\\nb",
            "^(\\w+\\s?)*$",
            "(x+x+)+y",
            "a+b",
        ] {
            let line = |len: usize| "a".repeat(len) + "\nxxxxxxxxxxxxxxxxxxxxxxxx c\n";
            let (short, long) = (work(pattern, &line(20_000)), work(pattern, &line(40_000)));
            assert!(
                long <= short * 21 / 10 + 10_000,
                "{pattern}: {short} for 20,000 and {long} for 40,000"
            );
            // And not much for each character: a few instructions.
            assert!(short <= 20_000 * 400, "{pattern}: {short}");
        }
    }

    #[test]
    fn any_text_can_be_made_a_pattern_that_finds_it() {
        let text = "f(x[0].y) * {2,3}^$ |a| \\d+? é";
        assert_eq!(
            escape(text),
            "f\\(x\\[0\\]\\.y\\) \\* \\{2,3\\}\\^\\$ \\|a\\| \\\\d\\+\\? é"
        );
        assert_eq!(found(&escape(text), text), [text]);
        let mut rng = Rng(9);
        let signs: Vec<char> = "ab(){}[]|*+?.^$\\-,01é ".chars().collect();
        for _ in 0..2000 {
            let text: String = (0..1 + rng.below(10))
                .map(|_| signs[rng.below(signs.len())])
                .collect();
            let hay = format!("Z{text}Z{text}");
            assert_eq!(
                found(&escape(&text), &hay),
                [&text[..], &text[..]],
                "{text:?}"
            );
        }
    }

    #[test]
    fn what_a_hit_is_replaced_with_names_its_groups() {
        use Part::{Group, Text};
        let text = |text: &str| Text(text.to_string());
        assert_eq!(template("plain", 2), [text("plain")]);
        assert_eq!(template("", 2), []);
        assert_eq!(template("$1-$2", 2), [Group(1), text("-"), Group(2)]);
        assert_eq!(
            template("<$0>$&", 0),
            [text("<"), Group(0), text(">"), Group(0)]
        );
        // A group that is not there is a `$` and a number.
        assert_eq!(template("$3", 2), [text("$3")]);
        assert_eq!(template("$1", 0), [text("$1")]);
        // Two digits name a group if there are that many.
        assert_eq!(template("$12", 12), [Group(12)]);
        assert_eq!(template("$12", 3), [Group(1), text("2")]);
        assert_eq!(template("$01", 3), [Group(1)]);
        assert_eq!(template("$00", 3), [Group(0), text("0")]);
        assert_eq!(template("$$1 $ \\$1", 1), [text("$1 $ $1")]);
        assert_eq!(
            template("a\\nb\\tc\\\\n\\x\\", 0),
            [text("a\nb\tc\\n\\x\\")]
        );
        assert_eq!(template("é$1ü", 1), [text("é"), Group(1), text("ü")]);
    }

    /// Not part of the normal run:
    /// `cargo test --offline --release -- --ignored --nocapture regex_timing`.
    #[test]
    #[ignore = "timing run on 34 MB of text"]
    fn regex_timing() {
        use std::time::Instant;
        let source = crate::colour::tests::rust_text(140_000);
        let rope = Rope::from_text(&source);
        println!("{} MB, {} lines", source.len() >> 20, rope.line_count());
        for pattern in [
            "sum_\\d+",
            "fn \\w+\\(",
            "\\bfn\\b",
            "[A-Z]\\w+",
            "\\d+",
            "\\w+",
            "total|limit",
            "^\\s*//.*$",
            "(\\w+)\\((\\w*)\\)",
            ".*total.*",
            "(a+)+b",
            "\\s+$",
            "",
        ] {
            let re = Regex::new(pattern, false, false).unwrap();
            let mut finder = Finder::new(64 * 1024);
            finder.start(0);
            let (mut starts, mut ends) = (Vec::new(), Vec::new());
            let start = Instant::now();
            let (mut slices, mut slowest) = (0, std::time::Duration::ZERO);
            loop {
                let one = Instant::now();
                let limits = Limits {
                    most: 10_000_000 - starts.len(),
                    budget: 1 << 20,
                    ..Limits::NONE
                };
                let stop = finder.run(&re, &rope, limits, &mut starts, &mut ends);
                slices += 1;
                slowest = slowest.max(one.elapsed());
                if stop != Stop::Spent {
                    break;
                }
            }
            let whole = start.elapsed();
            println!(
                "{pattern:?}: {} hits in {whole:.1?} ({:.0} MB/s), {slices} slices, slowest {slowest:.2?}",
                starts.len(),
                rope.len() as f64 / 1e6 / whole.as_secs_f64(),
            );
        }
        // One line of 20 MB of `a`.
        let line = Rope::from_text(&"a".repeat(20 << 20));
        for pattern in ["(a+)+b", "(a|aa)+$\\nb"] {
            let start = Instant::now();
            let slices = work(pattern, &line.to_string()) / 1000;
            println!(
                "{pattern:?} over 20 MB of a: {:.1?}, {slices} units of 1000",
                start.elapsed()
            );
        }
    }
}
