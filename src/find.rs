//! Find and replace in a file: where a piece of text, or what fits a
//! pattern (`regex.rs`), occurs in a `Rope`, and the text with every such
//! place replaced.
//!
//! A `Search` belongs to one text, as its colouring does. It is told what
//! is asked for (`set`), searches the text a slice at a time (`work`), so
//! that a long text never holds up a key, and keeps where every hit
//! starts. When the text is edited it does not begin again: it compares
//! the text with the copy it searched, and looks again only at what the
//! edit can have changed.
//!
//! Which hits there are is one question with one answer, wherever the
//! search begins: the first hit in the text, then the first that starts
//! where that one ended or later, and so on. So `aa` is in `aaaa` twice,
//! not three times.

use crate::editor::Put;
use crate::regex::{Finder, Groups, Limits, NOWHERE, Part, Regex, Stop};
use crate::rope::{Builder, Rope};
use std::ops::Range;

/// What is asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    /// Capitals and small letters are told apart.
    pub case: bool,
    /// Only where the text stands as a word of its own.
    pub word: bool,
    /// `text` is a pattern, as `regex.rs` reads it.
    pub regex: bool,
}

/// How much text `work` searches in one go. A hit is looked for from one
/// such stretch into the next, so nothing is lost where they meet.
const BLOCK: usize = 64 * 1024;
/// The most text an edit may have changed for the hits to be put right on
/// the spot. After a bigger change, such as a paste of megabytes, what
/// follows it is searched again a slice at a time.
const REPAIR_MOST: usize = 64 * 1024;
/// What a hit takes off the budget of a slice of `work`, in bytes: with
/// a hit in every few bytes, a megabyte takes ten times as long to
/// search as with none.
const HIT_COST: usize = 16;
/// The most hits that are kept, at eight bytes each. One blank is in
/// 350 MB of code 94 million times; past this many the search stops, and
/// the bar counts and steps through those it has.
const MOST_HITS: usize = 10_000_000;
/// The bytes of the longest character: how far beside a hit the text is
/// read to tell whether the hit stands as a word.
const NEAR: usize = 4;
/// How much text a pattern's search copies out of the rope at a time
/// where it searches on the spot, which is mostly a line or two.
const SPOT_BLOCK: usize = 4096;
/// What a pattern's search of the lines in view may cost for each line,
/// while the search proper has not got there: as much as a plain search
/// of this many bytes.
const SPOT_BUDGET: usize = 16 * 1024;
/// What putting a pattern's hits right after an edit may cost, for each
/// byte of `REPAIR_MOST`; past that they are found again in slices.
const REPAIR_COST: usize = 8;
/// What replacing a hit takes off the budget of a slice of
/// `replace_more`, in bytes, besides the text that is copied for it; and
/// what finding its groups takes, for each byte of the hit.
const REPLACE_COST: usize = 48;
const GROUPS_COST: usize = 8;

/// A letter as it is compared when case does not matter: its small
/// letter, where that is a single character as long in UTF-8 as the
/// letter itself. A hit is then always as long as what was asked for.
/// It leaves out a handful of letters, such as the Kelvin sign for `k`.
pub(crate) fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut small = c.to_lowercase();
    match (small.next(), small.next()) {
        (Some(letter), None) if letter.len_utf8() == c.len_utf8() => letter,
        _ => c,
    }
}

/// Letters, digits and `_` make words, as they do for Ctrl+Left and Right.
pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub(crate) fn utf8_len(first: u8) -> usize {
    match first {
        0..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// The character that starts at `at`, if a whole one is there.
fn char_at(hay: &[u8], at: usize) -> Option<char> {
    let len = utf8_len(*hay.get(at)?);
    std::str::from_utf8(hay.get(at..at + len)?)
        .ok()?
        .chars()
        .next()
}

/// The character that ends at `at`.
pub(crate) fn char_before(hay: &[u8], at: usize) -> Option<char> {
    let mut start = at.checked_sub(1)?;
    while start > 0 && at - start < NEAR && hay[start] & 0xC0 == 0x80 {
        start -= 1;
    }
    std::str::from_utf8(&hay[start..at]).ok()?.chars().next()
}

/// How often a byte turns up in ordinary text and code, roughly. The
/// search looks for the rarest byte of what is asked for and compares the
/// rest only where it finds that one.
pub(crate) fn commonness(byte: u8) -> u8 {
    match byte {
        b' ' => 9,
        b'e' | b't' | b'a' | b'o' | b'i' | b'n' | b's' | b'r' | b'l' => 8,
        b'a'..=b'z' => 6,
        b'\t' | b'_' | b'(' | b')' | b',' | b'.' | b';' | b':' | b'=' | b'"' => 5,
        b'0'..=b'9' => 4,
        b'A'..=b'Z' => 3,
        0x80.. => 2,
        _ => 1,
    }
}

/// The first place in `hay` that holds `a` or `b`. Whole stretches
/// without either are passed over 32 bytes at a time, in a loop the
/// compiler turns into a few wide comparisons.
pub(crate) fn find_either(hay: &[u8], a: u8, b: u8) -> Option<usize> {
    let is = |byte: &u8| *byte == a || *byte == b;
    let (stretches, rest) = hay.as_chunks::<32>();
    for (index, stretch) in stretches.iter().enumerate() {
        let mut any = false;
        for byte in stretch {
            any |= is(byte);
        }
        if any {
            return stretch.iter().position(is).map(|at| index * 32 + at);
        }
    }
    rest.iter().position(is).map(|at| stretches.len() * 32 + at)
}

/// How the places worth comparing are found.
enum Probe {
    /// By the byte `at` bytes into what is asked for: it is `a`, or `b`
    /// when that is its capital.
    Byte { at: usize, a: u8, b: u8 },
    /// By the start of any character that is not ASCII: for text without
    /// an ASCII character in it, when case does not matter.
    Lead,
}

/// What is asked for, made ready to be looked for.
struct Needle {
    /// As typed, or folded when case does not matter.
    bytes: Vec<u8>,
    fold: bool,
    /// All of it is ASCII.
    ascii: bool,
    /// For whole words: it starts, or ends, with a character that makes
    /// words, so the one beside it in the text must not.
    guard_start: bool,
    guard_end: bool,
    probe: Probe,
}

impl Needle {
    fn new(query: &Query) -> Option<Needle> {
        let (first, last) = (query.text.chars().next()?, query.text.chars().next_back()?);
        let fold_case = !query.case;
        let bytes = match fold_case {
            true => query.text.chars().map(fold).collect::<String>(),
            false => query.text.clone(),
        }
        .into_bytes();
        let rarest = bytes
            .iter()
            .enumerate()
            .filter(|(_, byte)| !fold_case || byte.is_ascii())
            .min_by_key(|(_, byte)| commonness(**byte));
        let probe = match rarest {
            Some((at, &a)) if fold_case => Probe::Byte {
                at,
                a,
                b: a.to_ascii_uppercase(),
            },
            Some((at, &a)) => Probe::Byte { at, a, b: a },
            None => Probe::Lead,
        };
        Some(Needle {
            ascii: bytes.is_ascii(),
            bytes,
            fold: fold_case,
            guard_start: query.word && is_word(first),
            guard_end: query.word && is_word(last),
            probe,
        })
    }

    /// What is asked for stands at `at` in `hay`.
    fn is_at(&self, hay: &[u8], at: usize) -> bool {
        let len = self.bytes.len();
        let Some(have) = hay.get(at..at + len) else {
            return false;
        };
        if !self.fold {
            return have == self.bytes;
        }
        if self.ascii {
            let same = |(have, want): (&u8, &u8)| have.to_ascii_lowercase() == *want;
            return have.iter().zip(&self.bytes).all(same);
        }
        // A character at a time: each must be as long as the one asked
        // for and fold to it.
        let mut i = 0;
        while i < len {
            let size = utf8_len(self.bytes[i]);
            let (have, want) = (&have[i..i + size], &self.bytes[i..i + size]);
            let same = have == want
                || char_at(have, 0).is_some_and(|c| {
                    c.len_utf8() == size && fold(c).encode_utf8(&mut [0; 4]).as_bytes() == want
                });
            if !same {
                return false;
            }
            i += size;
        }
        true
    }

    /// For whole words: no character that makes words stands right
    /// beside one at either end of the hit at `at`.
    fn stands_alone(&self, hay: &[u8], at: usize) -> bool {
        let end = at + self.bytes.len();
        !(self.guard_start && char_before(hay, at).is_some_and(is_word))
            && !(self.guard_end && char_at(hay, end).is_some_and(is_word))
    }

    /// Looks for hits that start in `from..to` of `text`: the first, then
    /// the first that starts where that one ended or later, and so on, up
    /// to `most` of them. Their starts are added to `out`. Returns where a
    /// search for more goes on: after the last hit when `most` were
    /// found, and otherwise at `to`, or after the last hit if that ended
    /// later. `from` may be any byte of the text.
    fn scan(
        &self,
        text: &Rope,
        (from, to): (usize, usize),
        most: usize,
        buf: &mut Vec<u8>,
        out: &mut Vec<usize>,
    ) -> usize {
        let len = self.bytes.len();
        // With the hit that starts last, and a character either side.
        let base = from.saturating_sub(NEAR);
        buf.clear();
        text.read_bytes(base..to + len + NEAR, buf);
        // In `buf`, a hit starts before `limit`: before `to`, and so that
        // it ends within the text.
        let limit = (to - base).min((buf.len() + 1).saturating_sub(len));
        let mut at = from - base;
        let mut found = 0;
        while at < limit {
            let next = match self.probe {
                Probe::Byte { at: off, a, b } => find_either(&buf[at + off..limit + off], a, b),
                Probe::Lead => buf[at..limit].iter().position(|&byte| byte >= 0xC0),
            };
            let Some(next) = next else {
                break;
            };
            at += next;
            if self.is_at(buf, at) && self.stands_alone(buf, at) {
                out.push(base + at);
                at += len;
                found += 1;
                if found == most {
                    return base + at;
                }
            } else {
                at += 1;
            }
        }
        (base + at).max(to)
    }
}

/// Where `what` first starts in `from..to` of `text`, letter for letter,
/// and with `word` only where it stands as a word of its own. This is
/// what Ctrl+D asks, and it is answered in one go, without a `Search`:
/// the question is another at every press. `from` may be any byte of
/// the text.
pub fn first_from(text: &Rope, what: &str, word: bool, from: usize, to: usize) -> Option<usize> {
    let needle = Needle::new(&Query {
        text: what.to_string(),
        case: true,
        word,
        regex: false,
    })?;
    let to = to.min(text.len());
    // What is asked for is read along with every stretch, so a long one
    // goes with stretches as long.
    let block = BLOCK.max(what.len());
    let (mut buf, mut hits) = (Vec::new(), Vec::new());
    let mut at = from;
    while at < to {
        let upto = (at + block).min(to);
        needle.scan(text, (at, upto), 1, &mut buf, &mut hits);
        if let Some(&hit) = hits.first() {
            return Some(hit);
        }
        at = upto;
    }
    None
}

/// A pattern with what it takes to look for it.
struct Pattern {
    regex: Regex,
    /// The machine of `work`, which goes on where it stopped.
    finder: Finder,
    /// `finder` is where `upto` says the search has got to; it is not
    /// after an edit, which sets the search back.
    live: bool,
    /// The whole text has been searched.
    done: bool,
    /// The machine for what is searched on the spot.
    spot: Finder,
    /// The furthest any search has read past the start of a hit, or of
    /// what did not become one; see `Finder::reach`.
    reach: usize,
    groups: Groups,
}

/// How what is asked for is looked for.
enum Engine {
    /// As text, by `Needle`: every hit is as long as what is asked for.
    Text(Needle),
    /// As a pattern: a hit can be of any length, none included.
    Pattern(Box<Pattern>),
}

/// The hits of one question in one text.
pub struct Search {
    query: Option<Query>,
    /// None while nothing is asked for, or nothing that can be read.
    engine: Option<Engine>,
    /// What is wrong with the pattern that is asked for.
    error: Option<String>,
    /// The text the hits are in: a copy, which costs nothing, of the text
    /// as it was when `set` was last called.
    text: Rope,
    /// Where each hit starts, in order. All the hits that start before
    /// `upto`, and none after.
    hits: Vec<usize>,
    /// Where each hit of a pattern ends; nothing for text, whose hits
    /// are all of one length.
    ends: Vec<usize>,
    /// How far the text has been searched: where `work` goes on.
    upto: usize,
    block: usize,
    repair_most: usize,
    most_hits: usize,
    buf: Vec<u8>,
    spare: Vec<usize>,
    /// The last hit of a pattern found ahead of the search for the lines
    /// in view; see `hits_in`.
    ahead: Option<Range<usize>>,
    /// A number that changes whenever the question or the text does:
    /// what was worked out for one number does not hold for another.
    stamp: u64,
    /// Bytes of text searched so far, for timing reports.
    pub read: u64,
}

impl Default for Search {
    fn default() -> Self {
        Search::new()
    }
}

impl Search {
    pub fn new() -> Search {
        Search {
            query: None,
            engine: None,
            error: None,
            text: Rope::new(),
            hits: Vec::new(),
            ends: Vec::new(),
            upto: 0,
            block: BLOCK,
            repair_most: REPAIR_MOST,
            most_hits: MOST_HITS,
            buf: Vec::new(),
            spare: Vec::new(),
            ahead: None,
            stamp: 0,
            read: 0,
        }
    }

    /// Says what is asked for in `text`; `None`, or a query without text,
    /// asks for nothing and lets go of everything. A new question starts
    /// the search from the top. The same question as before keeps what was
    /// found, put right for whatever has been edited in the text since.
    /// A pattern that cannot be read finds nothing; `error` says why.
    pub fn set(&mut self, text: &Rope, query: Option<&Query>) {
        if self.query.as_ref() == query {
            if self.engine.is_some() {
                self.follow(text);
            }
            return;
        }
        self.stamp += 1;
        self.query = query.cloned();
        self.error = None;
        self.engine = match query {
            Some(query) if query.regex && !query.text.is_empty() => {
                match Regex::new(&query.text, !query.case, query.word) {
                    Ok(regex) => Some(Engine::Pattern(Box::new(Pattern {
                        regex,
                        finder: Finder::new(self.block),
                        live: false,
                        done: false,
                        spot: Finder::new(self.block.min(SPOT_BLOCK)),
                        reach: 0,
                        groups: Groups::default(),
                    }))),
                    Err(why) => {
                        self.error = Some(why);
                        None
                    }
                }
            }
            Some(query) => Needle::new(query).map(Engine::Text),
            None => None,
        };
        self.hits = Vec::new();
        self.ends = Vec::new();
        self.upto = 0;
        self.ahead = None;
        self.text = match self.engine {
            Some(_) => text.clone(),
            None => Rope::new(),
        };
    }

    /// Keeps no more than `most` hits, where tests want fewer than
    /// millions.
    #[cfg(test)]
    pub fn keep_at_most(&mut self, most: usize) {
        self.most_hits = most;
    }

    /// The same question in another text, from its top: what was found
    /// in the text before is dropped, not put right. For a search that
    /// goes from file to file (`folder.rs`), which reads the pattern
    /// once and not again for every file.
    pub fn begin(&mut self, text: &Rope) {
        self.stamp += 1;
        self.hits.clear();
        self.ends.clear();
        self.upto = 0;
        self.ahead = None;
        if let Some(Engine::Pattern(pattern)) = &mut self.engine {
            (pattern.live, pattern.done, pattern.reach) = (false, false, 0);
        }
        self.text = match self.engine {
            Some(_) => text.clone(),
            None => Rope::new(),
        };
    }

    /// Lets go of the hits found so far, while the search goes on from
    /// where it has got to: for a caller that takes the hits slice by
    /// slice and has no use for the list of them all. After this the
    /// hits are no longer followed through edits, nor counted against
    /// the most that are kept.
    pub fn forget_hits(&mut self) {
        self.hits.clear();
        self.ends.clear();
    }

    /// Asks for nothing any more.
    pub fn clear(&mut self) {
        self.set(&Rope::new(), None);
    }

    /// What is wrong with the pattern that is asked for, if it cannot
    /// be read.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The whole text has been searched.
    fn complete(&self) -> bool {
        match &self.engine {
            Some(Engine::Text(_)) => self.upto >= self.text.len(),
            Some(Engine::Pattern(pattern)) => pattern.done,
            None => true,
        }
    }

    /// There is text left to search, and room for more hits.
    pub fn pending(&self) -> bool {
        !self.complete() && self.hits.len() < self.most_hits
    }

    /// The search stopped short of the end of the text, with as many
    /// hits as are kept: there may be more.
    pub fn cut_short(&self) -> bool {
        !self.complete() && !self.pending()
    }

    /// Where every hit found so far starts, in order. Complete once
    /// nothing is `pending`, unless the search was `cut_short`.
    pub fn hits(&self) -> &[usize] {
        &self.hits
    }

    /// Where the hit with this number ends.
    fn end_of(&self, index: usize) -> usize {
        match &self.engine {
            Some(Engine::Text(needle)) => self.hits[index] + needle.bytes.len(),
            _ => self.ends[index],
        }
    }

    /// The hit with this number, counting from 0. A hit of a pattern
    /// can be empty: a place in the text and nothing more.
    pub fn hit(&self, index: usize) -> Range<usize> {
        self.hits[index]..self.end_of(index)
    }

    /// How far the text has been searched: `hits` has all that start
    /// before this place.
    pub fn upto(&self) -> usize {
        self.upto
    }

    /// Which hit `range` is, counting from 0, if it is exactly one.
    pub fn index_of(&self, range: &Range<usize>) -> Option<usize> {
        self.engine.as_ref()?;
        let index = self.hits.binary_search(&range.start).ok()?;
        (self.end_of(index) == range.end).then_some(index)
    }

    /// How many numbered groups the pattern that is asked for has.
    pub fn groups(&self) -> usize {
        match &self.engine {
            Some(Engine::Pattern(pattern)) => pattern.regex.groups(),
            _ => 0,
        }
    }

    /// Searches up to `budget` more bytes of the text, a little over
    /// rather than under, and fewer where hits are many, since each hit
    /// takes time too; a pattern is charged for the work it makes, in
    /// the bytes a plain search would do in the same time. Returns
    /// whether there is text left to search.
    pub fn work(&mut self, budget: usize) -> bool {
        let Search {
            engine: Some(engine),
            text,
            hits,
            ends,
            upto,
            block,
            most_hits,
            buf,
            read,
            ..
        } = self
        else {
            return false;
        };
        // Room for the hits to come is taken in one piece, as many as
        // the text so far promises. A list of millions that grew by
        // doubling would be moved again and again, each time a pause.
        let make_room = |list: &mut Vec<usize>, upto: usize, soon: usize| {
            if list.capacity() - list.len() < soon && upto > 0 {
                let rest =
                    (text.len() - upto.min(text.len())) as u128 * list.len() as u128 / upto as u128;
                let rest = (rest as usize * 9 / 8).min(*most_hits - list.len());
                list.reserve(rest + soon);
            }
        };
        match engine {
            Engine::Text(needle) => {
                let mut left = budget;
                while *upto < text.len() && hits.len() < *most_hits && left > 0 {
                    make_room(hits, *upto, *block);
                    let (from, before) = (*upto, hits.len());
                    let to = (from + *block).min(text.len());
                    let most = *most_hits - before;
                    *upto = needle.scan(text, (from, to), most, buf, hits);
                    *read += (to - from) as u64;
                    // A hit costs about as much as passing over this many
                    // bytes.
                    let cost = (to - from) + HIT_COST * (hits.len() - before);
                    left = left.saturating_sub(cost);
                }
            }
            Engine::Pattern(pattern) => {
                if budget > 0 && !pattern.done && hits.len() < *most_hits {
                    if !std::mem::replace(&mut pattern.live, true) {
                        pattern.finder.start(*upto);
                    }
                    let soon = (budget / HIT_COST).min(*block) + 1;
                    make_room(hits, *upto, soon);
                    make_room(ends, *upto, soon);
                    let from = pattern.finder.at();
                    let limits = Limits {
                        most: *most_hits - hits.len(),
                        budget,
                        ..Limits::NONE
                    };
                    let stop = pattern.finder.run(&pattern.regex, text, limits, hits, ends);
                    pattern.reach = pattern.reach.max(pattern.finder.reach);
                    *read += pattern.finder.at().saturating_sub(from) as u64;
                    *upto = pattern.finder.settled().min(text.len());
                    if stop == Stop::End {
                        pattern.done = true;
                        *upto = text.len();
                    }
                }
            }
        }
        self.pending()
    }

    /// Adds to `out` the hits that have a part in `range`, for marking
    /// them; an empty hit counts if it is in `range` or at its end.
    /// Where the search has not got that far yet, that part of the text
    /// is searched here and now, so that the lines in view show their
    /// hits at once however long the text before them is. (Hits found
    /// this way are not kept. Where what is asked for can lie across
    /// itself, as `aa` does in `aaa`, they can sit one place off until
    /// the search arrives; and of a pattern, those are found that start
    /// in the lines asked for, in the order they are asked for, and end
    /// not too far on.)
    pub fn hits_in(&mut self, range: Range<usize>, out: &mut Vec<Range<usize>>) {
        let complete = self.complete();
        let Some(engine) = &mut self.engine else {
            return;
        };
        let end = range.end.min(self.text.len());
        match engine {
            Engine::Text(needle) => {
                let len = needle.bytes.len();
                // A hit that starts this early still reaches into the range.
                let first = range.start.saturating_sub(len - 1);
                let known = self.hits.partition_point(|&hit| hit < first)
                    ..self.hits.partition_point(|&hit| hit < end);
                out.extend(self.hits[known].iter().map(|&hit| hit..hit + len));
                let from = self.upto.max(first);
                if from < end {
                    self.spare.clear();
                    self.read += (end - from) as u64;
                    let ends = (from, end);
                    needle.scan(&self.text, ends, usize::MAX, &mut self.buf, &mut self.spare);
                    out.extend(self.spare.iter().map(|&hit| hit..hit + len));
                }
            }
            Engine::Pattern(pattern) => {
                let touches = |hit: &Range<usize>| match hit.is_empty() {
                    true => range.start <= hit.start && hit.start <= range.end,
                    false => hit.start < range.end && hit.end > range.start,
                };
                let known = self.ends.partition_point(|&end| end < range.start)
                    ..self.hits.partition_point(|&hit| hit <= range.end);
                let known = known.map(|index| self.hits[index]..self.ends[index]);
                out.extend(known.filter(&touches));
                if complete || self.upto > end {
                    return;
                }
                // From the start of the range, or from where a hit ended
                // that was found ahead for the range before this one.
                let mut from = self.upto.max(range.start);
                if let Some(last) = self.ahead.clone()
                    && last.start >= self.upto
                    && last.start < from
                    && last.end > from
                {
                    from = last.end;
                    out.push(last);
                }
                self.spare.clear();
                let mut ends = Vec::new();
                pattern.spot.start(from);
                // A hit without text can be at the very end of the range.
                let limits = Limits {
                    stop: end + 1,
                    budget: SPOT_BUDGET,
                    ..Limits::NONE
                };
                pattern.spot.run(
                    &pattern.regex,
                    &self.text,
                    limits,
                    &mut self.spare,
                    &mut ends,
                );
                self.read += pattern.spot.at().saturating_sub(from) as u64;
                let found = self
                    .spare
                    .iter()
                    .zip(&ends)
                    .map(|(&start, &end)| start..end);
                let before = out.len();
                out.extend(found.filter(&touches));
                if out.len() > before {
                    self.ahead = out.last().cloned();
                }
            }
        }
    }

    /// Takes `text` in place of the text that was searched, of which it
    /// is an edited copy, and puts the hits right.
    ///
    /// An edit can change a hit only within reach of it. For text that
    /// is the length of what is asked for, and one character more for
    /// whole words. For a pattern it is as far as the search has ever
    /// had to read on from where a hit starts, or from where none did,
    /// to know. Hits before that are kept, and hits after the edit are
    /// kept and moved by as much as the text grew. Between, the text is
    /// searched again. Since a hit starts no earlier than the one before
    /// it ended, the new hits can put a hit that follows them out of its
    /// place, and that one the next; so the search goes on until a hit
    /// of before turns up again, from which on they all stand.
    fn follow(&mut self, text: &Rope) {
        if text.same_as(&self.text) {
            return;
        }
        let complete = self.complete();
        self.stamp += 1;
        self.ahead = None;
        let old = std::mem::replace(&mut self.text, text.clone());
        let Search {
            engine: Some(engine),
            hits,
            ends,
            upto,
            repair_most,
            buf,
            read,
            ..
        } = self
        else {
            unreachable!("only a search that asks for something follows a text");
        };
        // For text, how long a hit is; for a pattern, how far it reads.
        let (len, reach) = match engine {
            Engine::Text(needle) => (Some(needle.bytes.len()), needle.bytes.len() + NEAR),
            Engine::Pattern(pattern) => (None, pattern.reach + NEAR),
        };
        let (start, end) = old.common_ends(text);
        let (old_len, new_len) = (old.len(), text.len());
        // The text is the same before `start`, and from `old_end` in the
        // old text and `new_end` in the new one on.
        let (old_end, new_end) = (old_len - end, new_len - end);
        let safe = start.saturating_sub(reach);
        let keep = hits.partition_point(|&hit| hit < safe);
        // Where a search goes on after a hit: where it ends, and after
        // an empty one a character on.
        let after = |start: usize, end: usize| if end > start { end } else { start + 1 };
        let end_of = |hits: &[usize], ends: &[usize], index: usize| match len {
            Some(len) => hits[index] + len,
            None => ends[index],
        };
        // Where the search goes on after the hits that are kept.
        let first = match keep.checked_sub(1) {
            Some(last) => safe.max(after(hits[last], end_of(hits, ends, last))),
            None => safe,
        };
        let mut give_up = |hits: &mut Vec<usize>, ends: &mut Vec<usize>, engine: &mut Engine| {
            // What was found from here on is found again by `work`.
            hits.truncate(keep);
            ends.truncate(keep.min(ends.len()));
            *upto = first.min(*upto);
            if let Engine::Pattern(pattern) = engine {
                (pattern.live, pattern.done) = (false, false);
            }
        };
        // Still searching, or too much to search at once.
        let changed = (new_end - start).saturating_add(if len.is_some() { 0 } else { reach });
        if !complete || changed > *repair_most {
            return give_up(hits, ends, engine);
        }
        // The hits from `kept` on are in text that did not change; in the
        // new text they are where `moved` says.
        let moved = |at: usize| at + new_len - old_len;
        let near = len.map_or(NEAR, |len| len + NEAR);
        let mut kept = hits.partition_point(|&hit| hit < old_end + near);
        // No hit that was not one before starts here or later: such a hit
        // is in reach of the edit, or lies across a hit that is given up.
        let mut horizon = new_end + near + len.unwrap_or(0);
        if len.is_none()
            && let Some(last) = kept.checked_sub(1).filter(|&last| last >= keep)
            && ends[last] > old_end
        {
            horizon = horizon.max(moved(ends[last]));
        }
        // A hit of a pattern can be empty, and so start where the text ends.
        let last_start = new_len + usize::from(len.is_none());
        let mut pos = first;
        let (mut fresh, mut fresh_ends) = (Vec::new(), Vec::new());
        let mut budget = repair_most.saturating_mul(REPAIR_COST);
        loop {
            while hits.get(kept).is_some_and(|&hit| moved(hit) < pos) {
                // Pushed out of its place by a new hit before it.
                horizon = horizon.max(moved(end_of(hits, ends, kept)));
                kept += 1;
            }
            let limit = match hits.get(kept) {
                Some(&hit) => horizon.min(moved(hit)),
                None => horizon,
            };
            let limit = limit.min(last_start);
            if pos >= limit {
                break;
            }
            let before = fresh.len();
            match engine {
                Engine::Text(needle) => {
                    *read += (limit - pos) as u64;
                    pos = needle.scan(text, (pos, limit), 1, buf, &mut fresh);
                }
                Engine::Pattern(pattern) => {
                    pattern.spot.start(pos);
                    let limits = Limits {
                        stop: limit,
                        most: 1,
                        budget,
                    };
                    let stop =
                        pattern
                            .spot
                            .run(&pattern.regex, text, limits, &mut fresh, &mut fresh_ends);
                    let read_to = pattern.spot.at();
                    *read += read_to.saturating_sub(pos) as u64;
                    budget = budget.saturating_sub(read_to.saturating_sub(pos) + 1);
                    pattern.reach = pattern.reach.max(pattern.spot.reach);
                    if stop == Stop::Spent || budget == 0 {
                        // More than can be done between two keys.
                        return give_up(hits, ends, engine);
                    }
                    if let (Some(&start), Some(&end)) = (fresh.last(), fresh_ends.last()) {
                        pos = after(start, end);
                    }
                }
            }
            if fresh.len() == before {
                break;
            }
        }
        let from = keep + fresh.len();
        hits.splice(keep..kept, fresh);
        for hit in &mut hits[from..] {
            *hit = moved(*hit);
        }
        if let Engine::Pattern(pattern) = engine {
            ends.splice(keep..kept, fresh_ends);
            for end in &mut ends[from..] {
                *end = moved(*end);
            }
            (pattern.live, pattern.done) = (false, true);
        }
        *upto = new_len;
    }

    /// Hands the pieces that the hit `hit` is replaced with to `put`:
    /// new text, and stretches of the text that was searched.
    fn expand(&mut self, hit: Range<usize>, parts: &[Part], mut put: impl FnMut(Piece)) {
        let mut groups: &[usize] = &[];
        if let Some(Engine::Pattern(pattern)) = &mut self.engine
            && parts.iter().any(|part| matches!(part, Part::Group(1..)))
        {
            let Pattern {
                regex,
                groups: found,
                ..
            } = &mut **pattern;
            groups = found.of(regex, &self.text, hit.clone());
        }
        for part in parts {
            match part {
                Part::Text(text) => put(Piece::New(text)),
                Part::Group(0) => put(Piece::Old(hit.clone())),
                Part::Group(number) => {
                    let start = groups.get(2 * number).copied().unwrap_or(NOWHERE);
                    let end = groups.get(2 * number + 1).copied().unwrap_or(NOWHERE);
                    if start <= end && end != NOWHERE {
                        put(Piece::Old(start..end));
                    }
                }
            }
        }
    }

    /// What the hit with this number is replaced with, when `parts` is
    /// what every hit is replaced with.
    pub fn replacement(&mut self, index: usize, parts: &[Part]) -> String {
        let hit = self.hit(index);
        let text = self.text.clone();
        let mut out = String::new();
        self.expand(hit, parts, |piece| match piece {
            Piece::New(new) => out.push_str(new),
            Piece::Old(range) => out.extend(text.chunks(range)),
        });
        out
    }

    /// Starts on a copy of the text in which every hit is replaced with
    /// `parts`. `caret` is a place in the text, such as the cursor; the
    /// copy will say where it is in the new text.
    pub fn replace_all(&self, parts: Vec<Part>, caret: usize) -> ReplaceAll {
        ReplaceAll {
            stamp: self.stamp,
            parts,
            built: Builder::new(),
            puts: Vec::new(),
            next: 0,
            at: 0,
            caret,
            caret_now: None,
        }
    }

    /// Goes on with `job` for about as long as a search of `budget`
    /// bytes takes. Returns whether every hit is done, or None if the
    /// text or the question is no longer the one `job` was started for,
    /// so that it has to be given up.
    pub fn replace_more(&mut self, job: &mut ReplaceAll, budget: usize) -> Option<bool> {
        if job.stamp != self.stamp || self.engine.is_none() {
            return None;
        }
        let text = self.text.clone();
        let parts = std::mem::take(&mut job.parts);
        let stop_at = job.built.work() + budget;
        while job.next < self.hits.len() && job.built.work() < stop_at {
            let hit = self.hit(job.next);
            job.built.push_rope(&text, job.at..hit.start);
            if job.caret_now.is_none() && hit.start >= job.caret {
                job.caret_now = Some(job.built.len() - (hit.start - job.caret));
            }
            let built = &mut job.built;
            let from = built.len();
            self.expand(hit.clone(), &parts, |piece| match piece {
                Piece::New(new) => built.push_str(new),
                Piece::Old(range) => built.push_rope(&text, range),
            });
            let come = built.len() - from;
            if hit.len() + come > 0 {
                job.puts.push(Put {
                    at: hit.start,
                    gone: hit.len(),
                    come,
                });
            }
            if job.caret_now.is_none() && hit.end >= job.caret {
                job.caret_now = Some(job.built.len());
            }
            let groups = match parts.iter().any(|part| matches!(part, Part::Group(1..))) {
                true => REPLACE_COST + GROUPS_COST * hit.len(),
                false => 0,
            };
            job.built.charge(REPLACE_COST + groups);
            job.at = hit.end;
            job.next += 1;
        }
        job.parts = parts;
        Some(job.next == self.hits.len())
    }

    /// The text that `job` made, once `replace_more` has said that all
    /// the hits are done: the text, where the caret is in it, how many
    /// hits were replaced, and every stretch of the old text that was
    /// replaced, in order. None if the job no longer fits.
    pub fn replaced(&self, mut job: ReplaceAll) -> Option<(Rope, usize, usize, Vec<Put>)> {
        if job.stamp != self.stamp || job.next != self.hits.len() {
            return None;
        }
        // The cursor was after the last hit: as far from the end as before.
        let caret = job.caret.max(job.at) - job.at + job.built.len();
        job.built.push_rope(&self.text, job.at..self.text.len());
        let caret = job.caret_now.unwrap_or(caret);
        // The list is kept with the step of undo.
        job.puts.shrink_to_fit();
        Some((job.built.finish(), caret, job.next, job.puts))
    }
}

/// A piece of what a hit is replaced with.
enum Piece<'a> {
    New(&'a str),
    /// This stretch of the text the hit is in.
    Old(Range<usize>),
}

/// A copy of a text, being made, in which every hit of a search is
/// replaced. It is made a slice at a time by `Search::replace_more`, so
/// that millions of hits do not hold up the window, and is one text at
/// the end, which goes into the document as one edit.
pub struct ReplaceAll {
    /// The `Search::stamp` of the hits it is made from.
    stamp: u64,
    parts: Vec<Part>,
    built: Builder,
    /// What the hits replaced so far were replaced with: where each was
    /// in the old text, and how long it and what stands for it are.
    puts: Vec<Put>,
    /// The number of the next hit to replace.
    next: usize,
    /// How far the old text has been taken over.
    at: usize,
    /// A place in the old text, and where it is in the new one once
    /// that is known.
    caret: usize,
    caret_now: Option<usize>,
}

impl ReplaceAll {
    /// How many hits have been replaced so far.
    pub fn done(&self) -> usize {
        self.next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rope::tests::Rng;

    fn query(text: &str, case: bool, word: bool) -> Query {
        Query {
            text: text.to_string(),
            case,
            word,
            regex: false,
        }
    }

    /// The hits of `query` in `text`, found the slow way: a character at
    /// a time, with nothing in common with the search but its rules.
    fn slowly(text: &str, query: &Query) -> Vec<usize> {
        let same = |a: char, b: char| {
            a == b
                || (!query.case
                    && a.len_utf8() == b.len_utf8()
                    && a.to_lowercase().eq(b.to_lowercase()))
        };
        let asked: Vec<char> = query.text.chars().collect();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut hits = Vec::new();
        let mut i = 0;
        while !asked.is_empty() && i + asked.len() <= chars.len() {
            let end = i + asked.len();
            let is_here = (0..asked.len()).all(|k| same(chars[i + k].1, asked[k]));
            let joined = |inner: char, outer: Option<&(usize, char)>| {
                is_word(inner) && outer.is_some_and(|outer| is_word(outer.1))
            };
            let alone = !query.word
                || !(joined(asked[0], i.checked_sub(1).map(|before| &chars[before]))
                    || joined(asked[asked.len() - 1], chars.get(end)));
            if is_here && alone {
                hits.push(chars[i].0);
                i = end;
            } else {
                i += 1;
            }
        }
        hits
    }

    /// The hits of a search that was left to finish.
    fn found(text: &str, query: &Query) -> Vec<usize> {
        let rope = Rope::from_text(text);
        let mut search = Search::new();
        search.set(&rope, Some(query));
        while search.work(1000) {}
        assert_eq!(search.hits(), slowly(text, query), "{query:?} in {text:?}");
        search.hits().to_vec()
    }

    #[test]
    fn every_hit_is_found_and_none_lies_across_another() {
        let text = "let total = sub_total + Total; // TOTAL of totals\n";
        assert_eq!(found(text, &query("total", true, false)), [4, 16, 43]);
        assert_eq!(
            found(text, &query("total", false, false)),
            [4, 16, 24, 34, 43]
        );
        assert_eq!(found(text, &query("TOTAL", false, false)).len(), 5);
        assert_eq!(found(text, &query("missing", false, false)), []);
        assert_eq!(found(text, &query("", false, false)), []);
        // Twice in four, not three times.
        assert_eq!(found("aaaa", &query("aa", true, false)), [0, 2]);
        assert_eq!(found("aaaaa", &query("aa", true, false)), [0, 2]);
        assert_eq!(found("-- ---- --", &query("--", true, false)), [0, 3, 5, 8]);
        // At the very start and the very end of the text.
        assert_eq!(found("abcab", &query("ab", true, false)), [0, 3]);
        assert_eq!(found("ab", &query("ab", true, false)), [0]);
        assert_eq!(found("a", &query("ab", true, false)), []);
    }

    #[test]
    fn whole_words_only_where_no_word_goes_on_beside_the_hit() {
        let text = "total sub_total totals (total) total2 a.total\ttotal";
        assert_eq!(found(text, &query("total", true, true)), [0, 24, 40, 46]);
        // The ends of what is asked for decide: one that ends in a sign
        // may be followed by anything, and one that starts with a sign
        // may follow anything.
        assert_eq!(found("f(x) g(x) ff(x)", &query("f(", true, true)), [0]);
        assert_eq!(
            found("a.len b.len a.lens", &query(".len", true, true)),
            [1, 7]
        );
        assert_eq!(found("x+y xx+yy", &query("+", true, true)), [1, 6]);
        // Letters of any alphabet make words, and so does `_`.
        assert_eq!(found("é été _é é_ (é)", &query("é", true, true)), [0, 18]);
        // With the case left open as well.
        assert_eq!(found("Id id ID idle", &query("id", false, true)), [0, 3, 6]);
    }

    #[test]
    fn case_is_left_open_for_letters_of_any_alphabet() {
        let text = "Été étés ÉTÉ ete; Яблоко яблоко ЯБЛОКО";
        assert_eq!(found(text, &query("été", false, false)), [0, 6, 13]);
        assert_eq!(found(text, &query("ÉTÉ", false, false)), [0, 6, 13]);
        assert_eq!(found(text, &query("été", true, false)), [6]);
        assert_eq!(found(text, &query("яблоко", false, false)), [24, 37, 50]);
        assert_eq!(found(text, &query("Блок", false, false)), [26, 39, 52]);
        assert_eq!(found(text, &query("блок", true, false)), [26, 39]);
        // A mix of ASCII and other letters.
        assert_eq!(
            found("Señor SEÑOR senor", &query("señor", false, false)),
            [0, 7]
        );
        // A hit is as long as what was asked for: the Kelvin sign is not
        // a `k`, being three bytes long.
        assert_eq!(found("k K \u{212A}", &query("k", false, false)), [0, 2]);
        assert_eq!(found("k K \u{212A}", &query("\u{212A}", false, false)), [4]);
        assert_eq!(found("ß ẞ", &query("ß", false, false)), [0]);
    }

    fn piece(rng: &mut Rng) -> &'static str {
        const PIECES: [&str; 24] = [
            "a", "a", "A", "b", "B", "ab", "aa", " ", " ", "_", "-", "--", "\n", "é", "É", "я",
            "Я", "x", "(", "1", "ß", "\u{212A}", "k", "ba",
        ];
        PIECES[rng.below(PIECES.len())]
    }

    fn random_text(rng: &mut Rng, pieces: usize) -> String {
        (0..pieces).map(|_| piece(rng)).collect()
    }

    fn random_query(rng: &mut Rng) -> Query {
        let mut text = String::new();
        for _ in 0..1 + rng.below(4) {
            let piece = piece(rng);
            if piece != "\n" {
                text.push_str(piece);
            }
        }
        if text.is_empty() {
            text.push('a');
        }
        query(&text, rng.below(2) == 0, rng.below(3) == 0)
    }

    fn boundary(rng: &mut Rng, text: &str) -> usize {
        let mut at = rng.below(text.len() + 1);
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    /// What is asked for can lie across itself, as `aa` does in `aaa`.
    fn overlaps_itself(query: &Query) -> bool {
        let chars: Vec<char> = query.text.chars().map(fold).collect();
        (1..chars.len()).any(|by| chars[by..] == chars[..chars.len() - by])
    }

    #[test]
    fn the_hits_are_right_after_any_edits_at_any_stage_of_the_search() {
        for seed in 1..=300u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let size = [40, 400, 6000][rng.below(3)];
            let pieces = rng.below(size);
            let mut model = random_text(&mut rng, pieces);
            let mut rope = Rope::from_text(&model);
            let mut asked = random_query(&mut rng);
            let mut search = Search::new();
            // Short stretches, so that hits lie across where they meet,
            // and a low limit, so that both ways of following an edit
            // are taken.
            search.block = 1 + rng.below(300);
            search.repair_most = [0, 30, 400, usize::MAX][rng.below(4)];
            let most = [3, 40, usize::MAX, usize::MAX][rng.below(4)];
            search.most_hits = most;
            search.set(&rope, Some(&asked));
            for step in 0..60 {
                match rng.below(10) {
                    0..=3 => {
                        search.work(rng.below(3 * search.block));
                    }
                    4 => while search.work(usize::MAX) {},
                    5..=7 => {
                        // An edit: something taken out, something put in.
                        let (a, b) = (boundary(&mut rng, &model), boundary(&mut rng, &model));
                        let (a, b) = (a.min(b), a.max(b).min(a.min(b) + 12));
                        let b = model.floor_char_boundary(b);
                        let pieces = rng.below(5) * rng.below(5);
                        let put = random_text(&mut rng, pieces);
                        rope.delete(a..b);
                        rope.insert(a, &put);
                        model.replace_range(a..b, &put);
                        search.set(&rope, Some(&asked));
                    }
                    8 => {
                        if rng.below(4) == 0 {
                            asked = random_query(&mut rng);
                        }
                        search.set(&rope, Some(&asked));
                    }
                    _ => {
                        // The hits of a part of the text, as for the
                        // lines in view.
                        let (a, b) = (rng.below(model.len() + 1), rng.below(model.len() + 9));
                        let (a, b) = (a.min(b), a.max(b));
                        let done = search.upto() >= model.len();
                        let all = slowly(&model, &asked);
                        let len = asked.text.len();
                        let mut got = Vec::new();
                        search.hits_in(a..b, &mut got);
                        assert!(got.iter().all(|hit| hit.len() == len));
                        let got: Vec<usize> = got.iter().map(|hit| hit.start).collect();
                        let touching: Vec<usize> = all
                            .iter()
                            .copied()
                            .filter(|&hit| hit + len > a && hit < b)
                            .collect();
                        if done || !overlaps_itself(&asked) {
                            assert_eq!(got, touching, "seed {seed} step {step}: {a}..{b}");
                        } else {
                            // One place off at the most: still text
                            // that fits, in order, not across itself.
                            let one = Rope::from_text(&model);
                            for pair in got.windows(2) {
                                assert!(pair[0] + len <= pair[1], "seed {seed} step {step}");
                            }
                            for &hit in &got {
                                let mut alone = Search::new();
                                alone.set(&one, Some(&asked));
                                let Some(Engine::Text(needle)) = &alone.engine else {
                                    panic!("text is looked for as text");
                                };
                                let mut out = Vec::new();
                                needle.scan(&one, (hit, hit + 1), 1, &mut Vec::new(), &mut out);
                                assert_eq!(out, [hit], "seed {seed} step {step}");
                            }
                        }
                    }
                }
                // What has been found so far is what there is up to there.
                let all = slowly(&model, &asked);
                let upto = search.upto();
                let so_far: Vec<usize> = all.iter().copied().filter(|&hit| hit < upto).collect();
                assert_eq!(
                    search.hits(),
                    so_far,
                    "seed {seed} step {step}: {asked:?}, searched to {upto} of {}",
                    model.len()
                );
                if let Some(&last) = search.hits().last() {
                    assert!(last + asked.text.len() <= upto);
                }
            }
            while search.work(usize::MAX) {}
            // All of them, or as many as are kept, from the top.
            let all = slowly(&model, &asked);
            let kept = search.hits().len();
            assert!(
                kept == all.len() || (kept >= most && kept < all.len()),
                "seed {seed}"
            );
            assert_eq!(search.hits(), &all[..kept], "seed {seed}");
            assert_eq!(
                search.cut_short(),
                search.upto() < model.len(),
                "seed {seed}"
            );
        }
    }

    #[test]
    fn a_hit_is_told_from_any_other_stretch_of_text() {
        let rope = Rope::from_text("one two one");
        let mut search = Search::new();
        search.set(&rope, Some(&query("one", true, false)));
        assert!(search.pending());
        assert!(!search.work(usize::MAX));
        assert_eq!((search.hits(), search.hit(1)), (&[0, 8][..], 8..11));
        assert_eq!(search.index_of(&(0..3)), Some(0));
        assert_eq!(search.index_of(&(8..11)), Some(1));
        assert_eq!(search.index_of(&(8..10)), None);
        assert_eq!(search.index_of(&(4..7)), None);
        // Asking for nothing lets go of the hits.
        search.set(&rope, None);
        assert!(!search.pending());
        assert_eq!((search.hits(), search.index_of(&(0..0))), (&[][..], None));
    }

    /// Every hit of `asked` in `text`, found the slow way: where it and,
    /// for a pattern, its groups start and end. None if that would take
    /// too long.
    fn slow_hits(text: &str, asked: &Query) -> Option<Vec<Vec<usize>>> {
        match asked.regex {
            true => crate::regex::tests::slowly(&asked.text, !asked.case, asked.word, text),
            false => {
                let len = asked.text.len();
                let hits = slowly(text, asked);
                Some(hits.into_iter().map(|hit| vec![hit, hit + len]).collect())
            }
        }
    }

    fn touches(hit: &Range<usize>, range: &Range<usize>) -> bool {
        match hit.is_empty() {
            true => range.start <= hit.start && hit.start <= range.end,
            false => hit.start < range.end && hit.end > range.start,
        }
    }

    /// `text` with every hit in `hits` replaced with `parts`, and where
    /// the replacement of each hit ends in it.
    fn replaced(text: &str, hits: &[Vec<usize>], parts: &[Part]) -> (String, Vec<usize>) {
        let (mut out, mut ends) = (String::new(), Vec::new());
        let mut at = 0;
        for slots in hits {
            out.push_str(&text[at..slots[0]]);
            for part in parts {
                match part {
                    Part::Text(new) => out.push_str(new),
                    Part::Group(number) => {
                        let (start, end) = (slots[2 * number], slots[2 * number + 1]);
                        if start != NOWHERE {
                            out.push_str(&text[start..end]);
                        }
                    }
                }
            }
            ends.push(out.len());
            at = slots[1];
        }
        out.push_str(&text[at..]);
        (out, ends)
    }

    #[test]
    fn patterns_are_followed_through_edits_and_every_hit_is_replaced() {
        let mut checked = 0;
        'seeds: for seed in 1..=500u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let size = [20, 150, 1200][rng.below(3)];
            let pieces = rng.below(size);
            let mut model = crate::regex::tests::random_text(&mut rng, pieces);
            let mut rope = Rope::from_text(&model);
            let random_query = |rng: &mut Rng| match rng.below(5) {
                0 => random_query(rng),
                _ => Query {
                    text: crate::regex::tests::random_regex(rng),
                    case: rng.below(3) > 0,
                    word: rng.below(4) == 0,
                    regex: true,
                },
            };
            let mut asked = random_query(&mut rng);
            let mut search = Search::new();
            search.block = 8 + rng.below(300);
            search.repair_most = [0, 30, 400, usize::MAX][rng.below(4)];
            let most = [3, 40, usize::MAX, usize::MAX][rng.below(4)];
            search.most_hits = most;
            search.set(&rope, Some(&asked));
            let Some(mut all) = slow_hits(&model, &asked) else {
                continue;
            };
            for step in 0..40 {
                let said = format!("seed {seed} step {step}: {asked:?} in {model:?}");
                match rng.below(10) {
                    0..=3 => {
                        search.work(rng.below(3 * search.block));
                    }
                    4 => while search.work(usize::MAX) {},
                    5..=7 => {
                        let (a, b) = (boundary(&mut rng, &model), boundary(&mut rng, &model));
                        let (a, b) = (a.min(b), a.max(b).min(a.min(b) + 12));
                        let b = model.floor_char_boundary(b);
                        let pieces = rng.below(5) * rng.below(5);
                        let put = crate::regex::tests::random_text(&mut rng, pieces);
                        rope.delete(a..b);
                        rope.insert(a, &put);
                        model.replace_range(a..b, &put);
                        search.set(&rope, Some(&asked));
                    }
                    8 => {
                        if rng.below(4) == 0 {
                            asked = random_query(&mut rng);
                        }
                        search.set(&rope, Some(&asked));
                    }
                    _ => {
                        // The hits of a part of the text, as for the
                        // lines in view.
                        let (a, b) = (rng.below(model.len() + 1), rng.below(model.len() + 9));
                        let range = a.min(b)..a.max(b);
                        let mut got = Vec::new();
                        search.hits_in(range.clone(), &mut got);
                        if !search.pending() && !search.cut_short() {
                            let touching: Vec<Range<usize>> = all
                                .iter()
                                .map(|slots| slots[0]..slots[1])
                                .filter(|hit| touches(hit, &range))
                                .collect();
                            assert_eq!(got, touching, "{said}: {range:?}");
                        }
                        for hit in &got {
                            assert!(hit.end <= model.len() && touches(hit, &range), "{said}");
                            assert!(model.is_char_boundary(hit.start), "{said}");
                            assert!(model.is_char_boundary(hit.end), "{said}");
                        }
                    }
                }
                match slow_hits(&model, &asked) {
                    Some(slow) => all = slow,
                    None => continue 'seeds,
                }
                // What has been found so far is what there is up to there:
                // the first hits of all, and the next one starts later.
                let upto = search.upto();
                let through = !search.pending() && !search.cut_short();
                let found: Vec<Range<usize>> = (0..search.hits().len())
                    .map(|index| search.hit(index))
                    .collect();
                let there: Vec<Range<usize>> = all.iter().map(|slots| slots[0]..slots[1]).collect();
                assert!(
                    there.starts_with(&found)
                        && there
                            .get(found.len())
                            .is_none_or(|next| !through && next.start >= upto),
                    "{said}: searched to {upto}, found {found:?}, there are {there:?}"
                );
            }
            while search.work(usize::MAX) {}
            let kept = search.hits().len();
            assert!(
                kept == all.len() || (kept >= most && kept < all.len()),
                "seed {seed}"
            );
            // Cut short with as many as are kept: there may be more.
            assert!(search.cut_short() || kept == all.len(), "seed {seed}");
            assert!(!search.cut_short() || kept >= most, "seed {seed}");
            for (index, slots) in all[..kept].iter().enumerate() {
                assert_eq!(search.hit(index), slots[0]..slots[1], "seed {seed}");
                assert_eq!(search.index_of(&(slots[0]..slots[1])), Some(index));
            }

            // Every hit that is kept replaced, a few at a time.
            const WITH: [&str; 8] = ["", "x", "<$0>", "$1", "é$2-$1$&", "a\\nb", "$1$1", "aa"];
            let with = WITH[rng.below(WITH.len())];
            let parts = match asked.regex {
                true => crate::regex::template(with, search.groups()),
                false => vec![Part::Text(with.to_string())],
            };
            let said = format!("seed {seed}: {asked:?} with {with:?} in {model:?}");
            let (want, ends) = replaced(&model, &all[..kept], &parts);
            for index in 0..kept.min(5) {
                let start = ends[index] - search.replacement(index, &parts).len();
                let before = index.checked_sub(1).map_or(0, |before| ends[before]);
                assert!(start >= before, "{said}");
                assert_eq!(
                    search.replacement(index, &parts),
                    want[start..ends[index]],
                    "{said}"
                );
            }
            let caret = boundary(&mut rng, &model);
            let mut job = search.replace_all(parts.clone(), caret);
            loop {
                match search.replace_more(&mut job, rng.below(200)) {
                    Some(true) => break,
                    Some(false) => assert!(job.done() < kept, "{said}"),
                    None => panic!("{said}: the text did not change"),
                }
            }
            let (new, new_caret, count, puts) = search.replaced(job).unwrap();
            assert_eq!((new.to_string(), count), (want.clone(), kept), "{said}");
            // The stretches that were replaced are all that is different:
            // the old text with what stands for each of them in the new
            // one is the new text.
            let (mut made, mut at) = (String::new(), 0);
            for put in &puts {
                made.push_str(&model[at..put.at]);
                let start = made.len();
                made.push_str(&want[start..start + put.come]);
                at = put.at + put.gone;
            }
            made.push_str(&model[at..]);
            assert_eq!(made, want, "{said}");
            // The cursor: before the hits that start at it or after it,
            // after those that end at it or before it, and at the end of
            // what replaced a hit it was inside of.
            let before = all[..kept].partition_point(|slots| slots[0] < caret);
            let want_caret = match before.checked_sub(1) {
                None => caret,
                Some(last) if all[last][1] >= caret => ends[last],
                Some(last) => ends[last] + caret - all[last][1],
            };
            assert_eq!(new_caret, want_caret, "{said}: cursor at {caret}");
            assert_eq!(rope.to_string(), model, "the text searched is as it was");
            // A job is given up when the text changes under it.
            let mut job = search.replace_all(parts, 0);
            rope.insert(0, "a");
            search.set(&rope, Some(&asked));
            assert_eq!(search.replace_more(&mut job, 100), None, "{said}");
            assert!(search.replaced(job).is_none());
            // The search follows the new text like any other edit.
            search.set(&new, Some(&asked));
            while search.work(usize::MAX) {}
            if let Some(after) = slow_hits(&want, &asked) {
                let kept = search.hits().len();
                assert!(kept == after.len() || kept >= most, "{said}");
                for (index, slots) in after[..kept].iter().enumerate() {
                    assert_eq!(search.hit(index), slots[0]..slots[1], "{said}");
                }
            }
            checked += 1;
        }
        assert!(checked > 400, "{checked}");
    }

    #[test]
    fn a_search_goes_from_text_to_text_and_lets_go_of_the_hits_it_was_asked_for() {
        let mut checked = 0;
        for seed in 1..=300u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let asked = match rng.below(3) {
                0 => random_query(&mut rng),
                _ => Query {
                    text: crate::regex::tests::random_regex(&mut rng),
                    case: rng.below(3) > 0,
                    word: rng.below(4) == 0,
                    regex: true,
                },
            };
            let mut search = Search::new();
            search.block = 8 + rng.below(300);
            search.set(&Rope::new(), Some(&asked));
            // One search, for one text after the other.
            for round in 0..4 {
                let size = [20, 150, 1200][rng.below(3)];
                let pieces = rng.below(size);
                let model = crate::regex::tests::random_text(&mut rng, pieces);
                let Some(all) = slow_hits(&model, &asked) else {
                    continue;
                };
                let all: Vec<Range<usize>> = all.iter().map(|hit| hit[0]..hit[1]).collect();
                search.begin(&Rope::from_text(&model));
                // The hits are taken slice by slice, and let go of.
                let mut taken = Vec::new();
                loop {
                    search.work(rng.below(3 * search.block));
                    taken.extend((0..search.hits().len()).map(|index| search.hit(index)));
                    search.forget_hits();
                    if !search.pending() {
                        break;
                    }
                }
                assert_eq!(
                    taken, all,
                    "seed {seed} round {round}: {asked:?} in {model:?}"
                );
                checked += usize::from(!all.is_empty());
            }
        }
        assert!(checked > 300, "{checked} texts with hits");
    }

    #[test]
    fn a_pattern_that_cannot_be_read_finds_nothing_and_says_why() {
        let rope = Rope::from_text("f(x) (y)");
        let mut search = Search::new();
        let pattern = |text: &str| Query {
            regex: true,
            ..query(text, true, false)
        };
        search.set(&rope, Some(&pattern("(")));
        assert_eq!(search.error(), Some("( is not closed"));
        assert!(!search.pending() && !search.cut_short() && !search.work(1000));
        assert_eq!(search.hits(), []);
        let mut marks = Vec::new();
        search.hits_in(0..8, &mut marks);
        assert_eq!(marks, []);
        // The same as text is found.
        search.set(&rope, Some(&query("(", true, false)));
        assert_eq!(search.error(), None);
        while search.work(1000) {}
        assert_eq!(search.hits(), [1, 5]);
        // One more character and it can be read.
        search.set(&rope, Some(&pattern("(\\w)")));
        assert_eq!(search.error(), None);
        while search.work(1000) {}
        assert_eq!(
            (search.hit(0), search.hit(1), search.groups()),
            (0..1, 2..3, 1)
        );
        search.set(&rope, Some(&pattern("\\((\\w)\\)")));
        while search.work(1000) {}
        assert_eq!((search.hit(0), search.hit(1)), (1..4, 5..8));
        let swap = crate::regex::template("[$1]", 1);
        assert_eq!(search.replacement(1, &swap), "[y]");
        // An edit far from a hit leaves it alone; one inside it does not.
        let mut edited = rope.clone();
        edited.insert(8, "!");
        search.set(&edited, Some(&pattern("\\((\\w)\\)")));
        assert!(!search.pending());
        assert_eq!(search.hits(), [1, 5]);
        edited.insert(2, "-");
        search.set(&edited, Some(&pattern("\\((\\w)\\)")));
        assert!(!search.pending(), "a small edit is put right on the spot");
        assert_eq!((search.hits(), search.hit(0)), (&[6][..], 6..9));
        search.set(&edited, Some(&pattern("")));
        assert!(search.error().is_none() && search.hits().is_empty());
    }

    /// Not part of the normal run:
    /// `cargo test --offline --release -- --ignored --nocapture find_timing`.
    #[test]
    #[ignore = "timing run on 34 MB of text"]
    fn find_timing() {
        use std::time::{Duration, Instant};
        let source = crate::colour::tests::rust_text(140_000);
        let mut rope = Rope::from_text(&source);
        println!("{} MB, {} lines", source.len() >> 20, rope.line_count());
        drop(source);
        let slice = 1 << 20;
        for (text, case, word, regex) in [
            ("sum_139999", true, false, false),
            ("no such thing", false, false, false),
            ("total", false, false, false),
            ("Total", true, false, false),
            ("i", true, true, false),
            ("e", false, false, false),
            (" ", true, false, false),
            ("ю", false, false, false),
            ("sum_\\d+", true, false, true),
            ("fn (\\w+)\\(", false, false, true),
            ("[A-Z]\\w+", true, false, true),
            ("\\d+", true, false, true),
            ("\\w+", true, false, true),
            ("^\\s*//.*$", true, false, true),
            ("\\s+$", true, false, true),
            (".*total.*", false, false, true),
            ("(a+)+b", true, false, true),
            ("^", true, false, true),
        ] {
            let asked = Query {
                regex,
                ..query(text, case, word)
            };
            let mut search = Search::new();
            let start = Instant::now();
            search.set(&rope, Some(&asked));
            let (mut slices, mut slowest) = (0, Duration::ZERO);
            loop {
                let one = Instant::now();
                let more = search.work(slice);
                slices += 1;
                slowest = slowest.max(one.elapsed());
                if !more {
                    break;
                }
            }
            let whole = start.elapsed();
            // A key typed in the middle of the text, and taken out again.
            let middle = rope.line_to_byte(rope.line_count() / 2);
            let edit = Instant::now();
            for _ in 0..50 {
                rope.insert(middle, "e");
                search.set(&rope, Some(&asked));
                rope.delete(middle..middle + 1);
                search.set(&rope, Some(&asked));
            }
            let per_edit = edit.elapsed() / 100;
            println!(
                "{text:?} case {case} word {word} regex {regex}: {} hits in {whole:?} ({:.0} MB/s), \
                 {slices} slices, slowest {slowest:?}; after an edit {per_edit:?}",
                search.hits().len(),
                rope.len() as f64 / 1e6 / whole.as_secs_f64(),
            );
            assert!(!search.pending());
        }
    }
}
