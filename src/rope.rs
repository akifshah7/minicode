//! Text storage. The text is cut into small UTF-8 pieces that sit in the
//! leaves of a balanced tree; every branch remembers how many bytes and line
//! breaks lie under each child. Inserting, deleting and finding a line all walk
//! one path from the root, so their cost grows with the logarithm of the file
//! size, not the size itself.
//!
//! Nodes are reference counted and copied only when shared, so cloning a
//! `Rope` is cheap and gives an unchanging snapshot.

use std::ops::Range;
use std::sync::Arc;

const MAX_LEAF: usize = 4096;
const MAX_KIDS: usize = 32;
/// Text is inserted in pieces of at most this size, so one piece never
/// overfills a leaf by more than a split can fix.
const MAX_PIECE: usize = MAX_LEAF / 2;
/// Fill levels used when building from a whole file: not full, so that the
/// first edits do not immediately split nodes.
const BUILD_LEAF: usize = MAX_LEAF * 3 / 4;
const BUILD_KIDS: usize = MAX_KIDS * 3 / 4;

#[derive(Clone)]
enum Node {
    Leaf(String),
    Branch(Vec<Kid>),
}

/// A child pointer together with the totals of everything below it.
#[derive(Clone)]
struct Kid {
    bytes: usize,
    breaks: usize,
    node: Arc<Node>,
}

fn count_breaks(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b == b'\n').count()
}

/// The largest char boundary of `s` that is not after `at`.
fn floor_boundary(s: &str, mut at: usize) -> usize {
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl Kid {
    fn leaf(text: String) -> Kid {
        Kid {
            bytes: text.len(),
            breaks: count_breaks(text.as_bytes()),
            node: Arc::new(Node::Leaf(text)),
        }
    }

    fn branch(kids: Vec<Kid>) -> Kid {
        Kid {
            bytes: kids.iter().map(|k| k.bytes).sum(),
            breaks: kids.iter().map(|k| k.breaks).sum(),
            node: Arc::new(Node::Branch(kids)),
        }
    }
}

#[derive(Clone)]
pub struct Rope {
    root: Kid,
}

impl Default for Rope {
    fn default() -> Self {
        Rope::new()
    }
}

impl Rope {
    pub fn new() -> Rope {
        Rope {
            root: Kid::leaf(String::new()),
        }
    }

    pub fn from_text(text: &str) -> Rope {
        let mut level = Vec::with_capacity(text.len() / BUILD_LEAF + 1);
        let mut rest = text;
        while !rest.is_empty() {
            let cut = floor_boundary(rest, rest.len().min(BUILD_LEAF));
            level.push(Kid::leaf(rest[..cut].to_string()));
            rest = &rest[cut..];
        }
        Rope::from_leaves(level)
    }

    /// A tree over `level`, which is the pieces of a text in order.
    fn from_leaves(mut level: Vec<Kid>) -> Rope {
        if level.is_empty() {
            return Rope::new();
        }
        while level.len() > 1 {
            let mut above = Vec::with_capacity(level.len() / BUILD_KIDS + 1);
            let mut kids = level.into_iter();
            loop {
                let group: Vec<Kid> = kids.by_ref().take(BUILD_KIDS).collect();
                if group.is_empty() {
                    break;
                }
                above.push(Kid::branch(group));
            }
            level = above;
        }
        Rope {
            root: level.pop().unwrap(),
        }
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.root.bytes
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.root.bytes == 0
    }

    /// Number of lines: one more than the number of line breaks, so an empty
    /// text has one (empty) line.
    pub fn line_count(&self) -> usize {
        self.root.breaks + 1
    }

    /// Inserts `text` at byte offset `at`, which must be a char boundary.
    pub fn insert(&mut self, at: usize, text: &str) {
        assert!(
            at <= self.len(),
            "insert at {at} is past the end ({})",
            self.len()
        );
        let mut at = at;
        let mut rest = text;
        while !rest.is_empty() {
            let cut = floor_boundary(rest, rest.len().min(MAX_PIECE));
            if let Some(sibling) = insert_piece(&mut self.root, at, &rest[..cut]) {
                let old = std::mem::replace(&mut self.root, Kid::leaf(String::new()));
                self.root = Kid::branch(vec![old, sibling]);
            }
            at += cut;
            rest = &rest[cut..];
        }
    }

    /// Adds the text of `other` at the end, as the nodes it is: nothing of
    /// either text is read or copied, whatever their sizes. This is how a
    /// file that is read a part at a time grows.
    pub fn append(&mut self, other: &Rope) {
        if other.len() == 0 {
            return;
        }
        if self.len() == 0 {
            *self = other.clone();
            return;
        }
        if other.len() <= MAX_LEAF {
            // Too little for nodes of its own: many such would leave a
            // tree of crumbs.
            let at = self.len();
            for chunk in other.chunks(0..other.len()) {
                self.insert(self.len(), chunk);
            }
            debug_assert_eq!(self.len(), at + other.len());
            return;
        }
        // A text that is lower than what comes after it is stood on
        // branches of one child until it is as high.
        let theirs = other.height();
        let mut mine = self.height();
        while mine < theirs {
            self.root = Kid::branch(vec![self.root.clone()]);
            mine += 1;
        }
        let sibling = if mine == theirs {
            Some(other.root.clone())
        } else {
            append_node(&mut self.root, mine - theirs, &other.root)
        };
        if let Some(sibling) = sibling {
            let old = std::mem::replace(&mut self.root, Kid::leaf(String::new()));
            self.root = Kid::branch(vec![old, sibling]);
        }
    }

    /// Removes the bytes in `range`, whose ends must be char boundaries.
    pub fn delete(&mut self, range: Range<usize>) {
        assert!(
            range.start <= range.end && range.end <= self.len(),
            "delete {range:?} is out of bounds"
        );
        if range.is_empty() {
            return;
        }
        if range.start == 0 && range.end == self.len() {
            *self = Rope::new();
            return;
        }
        delete_range(&mut self.root, range.start, range.end);
        // A root with a single child is one level too many.
        loop {
            let only = match &*self.root.node {
                Node::Branch(kids) if kids.len() == 1 => kids[0].clone(),
                _ => break,
            };
            self.root = only;
        }
    }

    /// The piece of text holding byte `at`, and the offset where that piece
    /// starts. At the very end this is the last piece.
    fn leaf_at(&self, at: usize) -> (&str, usize) {
        let mut kid = &self.root;
        let mut base = 0;
        let mut off = at;
        loop {
            match &*kid.node {
                Node::Leaf(text) => return (text, base),
                Node::Branch(kids) => {
                    let mut i = 0;
                    while i + 1 < kids.len() && off >= kids[i].bytes {
                        off -= kids[i].bytes;
                        base += kids[i].bytes;
                        i += 1;
                    }
                    kid = &kids[i];
                }
            }
        }
    }

    /// How many branches stand over a piece of the text.
    fn height(&self) -> usize {
        let mut kid = &self.root;
        let mut height = 0;
        while let Node::Branch(kids) = &*kid.node {
            kid = &kids[0];
            height += 1;
        }
        height
    }

    /// The text in `range` as a run of borrowed pieces.
    pub fn chunks(&self, range: Range<usize>) -> Chunks<'_> {
        let end = range.end.min(self.len());
        Chunks {
            rope: self,
            pos: range.start.min(end),
            end,
        }
    }

    /// Adds the bytes in `range` to `out`. Unlike `chunks`, the ends of the
    /// range may fall inside a character; a search reads the text this way.
    pub fn read_bytes(&self, range: Range<usize>, out: &mut Vec<u8>) {
        let end = range.end.min(self.len());
        let mut pos = range.start;
        while pos < end {
            let (text, base) = self.leaf_at(pos);
            let to = text.len().min(end - base);
            out.extend_from_slice(&text.as_bytes()[pos - base..to]);
            pos = base + to;
        }
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        let mut out = String::with_capacity(range.end.saturating_sub(range.start));
        for chunk in self.chunks(range) {
            out.push_str(chunk);
        }
        out
    }

    pub fn char_at(&self, at: usize) -> Option<char> {
        if at >= self.len() {
            return None;
        }
        let (text, base) = self.leaf_at(at);
        text[at - base..].chars().next()
    }

    pub fn char_before(&self, at: usize) -> Option<char> {
        if at == 0 || at > self.len() {
            return None;
        }
        // Pieces are cut on char boundaries, so the char that ends at `at`
        // lies wholly inside the piece holding its last byte.
        let (text, base) = self.leaf_at(at - 1);
        text[..at - base].chars().next_back()
    }

    /// The last place between two characters that is not after `at`.
    pub fn floor_char(&self, at: usize) -> usize {
        if at >= self.len() {
            return self.len();
        }
        let (text, base) = self.leaf_at(at);
        base + floor_boundary(text, at - base)
    }

    /// The line (counting from 0) that byte offset `at` is on.
    pub fn byte_to_line(&self, at: usize) -> usize {
        let at = at.min(self.len());
        let mut kid = &self.root;
        let mut off = at;
        let mut line = 0;
        loop {
            match &*kid.node {
                Node::Leaf(text) => return line + count_breaks(&text.as_bytes()[..off]),
                Node::Branch(kids) => {
                    let mut i = 0;
                    while i + 1 < kids.len() && off >= kids[i].bytes {
                        off -= kids[i].bytes;
                        line += kids[i].breaks;
                        i += 1;
                    }
                    kid = &kids[i];
                }
            }
        }
    }

    /// The byte offset where `line` (counting from 0) starts; the end of the
    /// text for a line past the last.
    pub fn line_to_byte(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        if line > self.root.breaks {
            return self.len();
        }
        // Find the `line`-th line break; the line starts right after it.
        let mut kid = &self.root;
        let mut base = 0;
        let mut wanted = line;
        loop {
            match &*kid.node {
                Node::Leaf(text) => {
                    let mut seen = 0;
                    for (i, &b) in text.as_bytes().iter().enumerate() {
                        if b == b'\n' {
                            seen += 1;
                            if seen == wanted {
                                return base + i + 1;
                            }
                        }
                    }
                    unreachable!("line break totals disagree with the text");
                }
                Node::Branch(kids) => {
                    let mut i = 0;
                    while wanted > kids[i].breaks {
                        wanted -= kids[i].breaks;
                        base += kids[i].bytes;
                        i += 1;
                    }
                    kid = &kids[i];
                }
            }
        }
    }

    /// The bytes of `line` without its line break.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.line_to_byte(line);
        let end = if line < self.root.breaks {
            self.line_to_byte(line + 1) - 1
        } else {
            self.len()
        };
        start..end.max(start)
    }

    /// Calls `f` with each line from `first` on, without its line break,
    /// until `f` returns false or the text ends.
    pub fn each_line(&self, first: usize, mut f: impl FnMut(&str) -> bool) {
        if first >= self.line_count() {
            return;
        }
        // The start of a line that began in an earlier piece.
        let mut carry = String::new();
        for chunk in self.chunks(self.line_to_byte(first)..self.len()) {
            let mut rest = chunk;
            while let Some(end) = rest.find('\n') {
                let go_on = if carry.is_empty() {
                    f(&rest[..end])
                } else {
                    carry.push_str(&rest[..end]);
                    let go_on = f(&carry);
                    carry.clear();
                    go_on
                };
                if !go_on {
                    return;
                }
                rest = &rest[end + 1..];
            }
            carry.push_str(rest);
        }
        f(&carry);
    }

    /// The two ropes are one and the same tree, as a copy and its original
    /// are until one of them is changed. Then the texts are equal too.
    pub fn same_as(&self, other: &Rope) -> bool {
        Arc::ptr_eq(&self.root.node, &other.root.node)
    }

    /// How many bytes the two texts share at their start, and how many of
    /// what follows that they share at their end. Made for a rope and an
    /// edited copy of it: whatever the two still have in common is passed
    /// over without being read, so the cost goes with the size of the
    /// edit and not of the text. Both counts are safe but can fall short
    /// of the most there is by up to a piece, and they may fall inside a
    /// character.
    pub fn common_ends(&self, other: &Rope) -> (usize, usize) {
        let start = common(&self.root, &other.root, true);
        let end = common(&self.root, &other.root, false);
        (start, end.min(self.len().min(other.len()) - start))
    }
}

/// Makes a new text out of stretches of an old one and new pieces put
/// between them, from its start to its end: what replacing every hit of a
/// search comes to. A part of the old text that goes in whole is not
/// copied but shared with the old text, as the piece or the whole branch
/// of the tree that it is, without so much as looking into it. So a few
/// changes in a long text cost little time and little memory, and the
/// two texts can still be compared by what they share
/// (`Rope::common_ends`). Many changes cost one pass over the text,
/// however many they are.
#[derive(Default)]
pub struct Builder {
    /// The nodes that are done, by how high they stand over their
    /// pieces: pieces first, then branches of pieces, and so on. Each
    /// list is in the order of the text, and what is in a list comes
    /// after everything in the lists of higher nodes.
    levels: Vec<Vec<Kid>>,
    /// The end of the text so far, not yet made into a piece.
    tail: String,
    /// How long the text is so far.
    len: usize,
    /// What it has cost so far: see `work`.
    work: usize,
}

/// What a part that is shared adds to `Builder::work`.
const SHARE_COST: usize = 32;

impl Builder {
    pub fn new() -> Builder {
        Builder::default()
    }

    /// How many bytes have been put in.
    pub fn len(&self) -> usize {
        self.len
    }

    /// How much there was to do so far, in bytes of text copied: a
    /// part that is shared counts for a few, and `charge` adds more.
    pub fn work(&self) -> usize {
        self.work
    }

    pub fn charge(&mut self, work: usize) {
        self.work += work;
    }

    /// Makes the nodes of `height` that are done into branches, which
    /// stand one higher.
    fn raise(&mut self, height: usize) {
        if self.levels.len() <= height + 1 {
            self.levels.resize_with(height + 2, Vec::new);
        }
        let mut kids = std::mem::take(&mut self.levels[height]).into_iter();
        loop {
            let group: Vec<Kid> = kids.by_ref().take(BUILD_KIDS).collect();
            if group.is_empty() {
                break;
            }
            self.levels[height + 1].push(Kid::branch(group));
        }
    }

    /// Adds a node of `height` at the end. What is done of lower nodes
    /// comes before it in the text, and is made as high as it first.
    fn put(&mut self, kid: Kid, height: usize) {
        for lower in 0..height {
            self.raise(lower);
        }
        if self.levels.len() <= height {
            self.levels.resize_with(height + 1, Vec::new);
        }
        self.levels[height].push(kid);
    }

    /// Adds `text` at the end.
    pub fn push_str(&mut self, text: &str) {
        self.len += text.len();
        self.work += text.len();
        let mut rest = text;
        while !rest.is_empty() {
            // Up to a piece of the size a text is built with, and to the
            // end of the character that goes over that.
            let mut cut = rest
                .len()
                .min(BUILD_LEAF.saturating_sub(self.tail.len()).max(1));
            while !rest.is_char_boundary(cut) {
                cut += 1;
            }
            self.tail.push_str(&rest[..cut]);
            rest = &rest[cut..];
            if self.tail.len() >= BUILD_LEAF {
                let piece = Kid::leaf(std::mem::take(&mut self.tail));
                self.put(piece, 0);
            }
        }
    }

    /// Adds the part of `rope` in `range`, whose ends must be char
    /// boundaries, at the end.
    pub fn push_rope(&mut self, rope: &Rope, range: Range<usize>) {
        let range = range.start..range.end.min(rope.len());
        if !range.is_empty() {
            self.push_node(&rope.root, rope.height(), 0, &range);
        }
    }

    /// Adds what the node `kid`, which is `height` over its pieces and
    /// starts at `base`, has of `range`.
    fn push_node(&mut self, kid: &Kid, height: usize, base: usize, range: &Range<usize>) {
        let whole = range.start <= base && base + kid.bytes <= range.end;
        if whole && height > 0 && self.tail.is_empty() {
            // All of a branch: shared as it is, unread.
            self.len += kid.bytes;
            self.work += SHARE_COST;
            return self.put(kid.clone(), height);
        }
        let text = match &*kid.node {
            Node::Leaf(text) => text,
            Node::Branch(kids) => {
                let mut at = base;
                for child in kids {
                    if at >= range.end {
                        break;
                    }
                    if at + child.bytes > range.start {
                        self.push_node(child, height - 1, at, range);
                    }
                    at += child.bytes;
                }
                return;
            }
        };
        if whole && self.tail.len() + text.len() > MAX_LEAF && self.tail.len() >= MAX_LEAF / 4 {
            // What came before it is enough for a piece of its own.
            let piece = Kid::leaf(std::mem::take(&mut self.tail));
            self.put(piece, 0);
        }
        if whole && self.tail.is_empty() {
            self.len += text.len();
            self.work += SHARE_COST;
            self.put(kid.clone(), 0);
        } else if whole {
            // With the little that came before it: one piece if it
            // fits, and two halves if not. Either way what comes next
            // can be shared again.
            self.len += text.len();
            self.work += text.len();
            self.tail.push_str(text);
            if self.tail.len() > MAX_LEAF {
                let mid = floor_boundary(&self.tail, self.tail.len() / 2);
                let right = self.tail.split_off(mid);
                let left = Kid::leaf(std::mem::replace(&mut self.tail, right));
                self.put(left, 0);
            }
            let piece = Kid::leaf(std::mem::take(&mut self.tail));
            self.put(piece, 0);
        } else {
            let (from, to) = (base.max(range.start), (base + text.len()).min(range.end));
            self.push_str(&text[from - base..to - base]);
        }
    }

    /// The text that was put together.
    pub fn finish(mut self) -> Rope {
        if !self.tail.is_empty() {
            let piece = Kid::leaf(std::mem::take(&mut self.tail));
            self.put(piece, 0);
        }
        // Everything is raised until one node stands over all of it.
        let mut height = 0;
        while height + 1 < self.levels.len() || self.levels.last().is_some_and(|top| top.len() > 1)
        {
            self.raise(height);
            height += 1;
        }
        let Some(mut root) = self.levels.pop().and_then(|mut top| top.pop()) else {
            return Rope::new();
        };
        // A branch with a single child is one level too many.
        loop {
            let only = match &*root.node {
                Node::Branch(kids) if kids.len() == 1 => kids[0].clone(),
                _ => break,
            };
            root = only;
        }
        Rope { root }
    }
}

/// A walk over the nodes of a rope from one end, one node at a time, that
/// can pass over a whole node or go into it.
struct Walk<'a> {
    /// The way down to the node: at each level the children and which one.
    path: Vec<(&'a [Kid], usize)>,
    /// The node the walk is at; none once it is through.
    at: Option<&'a Kid>,
    forward: bool,
}

impl<'a> Walk<'a> {
    fn new(root: &'a Kid, forward: bool) -> Walk<'a> {
        Walk {
            path: Vec::new(),
            at: Some(root),
            forward,
        }
    }

    /// Goes to the first child of the node the walk is at, seen from the
    /// end the walk started from. A node without children is passed over.
    fn enter(&mut self) {
        match self.at.map(|kid| &*kid.node) {
            Some(Node::Branch(kids)) if !kids.is_empty() => {
                let i = if self.forward { 0 } else { kids.len() - 1 };
                self.path.push((kids, i));
                self.at = Some(&kids[i]);
            }
            _ => self.pass(),
        }
    }

    /// Goes to the node that follows everything below the one it is at.
    fn pass(&mut self) {
        while let Some((kids, i)) = self.path.last_mut() {
            let next = if self.forward {
                Some(*i + 1).filter(|&n| n < kids.len())
            } else {
                i.checked_sub(1)
            };
            if let Some(next) = next {
                *i = next;
                self.at = Some(&kids[next]);
                return;
            }
            self.path.pop();
        }
        self.at = None;
    }
}

/// The bytes two trees share at their start (`forward`) or at their end.
/// Both walks are always the same number of bytes in. Where the two have
/// the same node there, it is passed over whole; otherwise the walk goes
/// into the larger of the two, down to the first pair of pieces that
/// differ.
fn common(a: &Kid, b: &Kid, forward: bool) -> usize {
    let (mut a, mut b) = (Walk::new(a, forward), Walk::new(b, forward));
    let mut same = 0;
    while let (Some(x), Some(y)) = (a.at, b.at) {
        if Arc::ptr_eq(&x.node, &y.node) {
            same += x.bytes;
            a.pass();
            b.pass();
            continue;
        }
        match (&*x.node, &*y.node) {
            (Node::Leaf(s), Node::Leaf(t)) => {
                let (s, t) = (s.as_bytes(), t.as_bytes());
                let shared = if forward {
                    s.iter().zip(t).take_while(|(p, q)| p == q).count()
                } else {
                    s.iter()
                        .rev()
                        .zip(t.iter().rev())
                        .take_while(|(p, q)| p == q)
                        .count()
                };
                same += shared;
                if shared < s.len() || shared < t.len() {
                    break;
                }
                a.pass();
                b.pass();
            }
            (Node::Branch(_), Node::Leaf(_)) => a.enter(),
            (Node::Leaf(_), Node::Branch(_)) => b.enter(),
            (Node::Branch(_), Node::Branch(_)) => {
                if x.bytes >= y.bytes {
                    a.enter();
                }
                if y.bytes >= x.bytes {
                    b.enter();
                }
            }
        }
    }
    same
}

impl std::fmt::Display for Rope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for chunk in self.chunks(0..self.len()) {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

pub struct Chunks<'a> {
    rope: &'a Rope,
    pos: usize,
    end: usize,
}

impl<'a> Iterator for Chunks<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        if self.pos >= self.end {
            return None;
        }
        let (text, base) = self.rope.leaf_at(self.pos);
        let from = self.pos - base;
        let to = text.len().min(self.end - base);
        self.pos = base + to;
        Some(&text[from..to])
    }
}

/// Inserts a piece no longer than `MAX_PIECE`. When the node had to split,
/// returns the new right-hand sibling for the caller to place after it.
fn insert_piece(kid: &mut Kid, at: usize, piece: &str) -> Option<Kid> {
    match Arc::make_mut(&mut kid.node) {
        Node::Leaf(text) => {
            text.insert_str(at, piece);
            if text.len() <= MAX_LEAF {
                kid.bytes += piece.len();
                kid.breaks += count_breaks(piece.as_bytes());
                return None;
            }
            let mid = floor_boundary(text, text.len() / 2);
            let right = text.split_off(mid);
            kid.bytes = text.len();
            kid.breaks = count_breaks(text.as_bytes());
            Some(Kid::leaf(right))
        }
        Node::Branch(kids) => {
            // At a boundary between two children the text joins the left one.
            let mut i = 0;
            let mut off = at;
            while i + 1 < kids.len() && off > kids[i].bytes {
                off -= kids[i].bytes;
                i += 1;
            }
            if let Some(sibling) = insert_piece(&mut kids[i], off, piece) {
                kids.insert(i + 1, sibling);
            }
            let split = if kids.len() > MAX_KIDS {
                Some(Kid::branch(kids.split_off(kids.len() / 2)))
            } else {
                None
            };
            kid.bytes = kids.iter().map(|k| k.bytes).sum();
            kid.breaks = kids.iter().map(|k| k.breaks).sum();
            split
        }
    }
}

/// Puts the node `other` after the last node of its height under `kid`,
/// which stands `above` levels higher. When `kid` had to split, returns
/// the new right-hand sibling for the caller to place after it.
fn append_node(kid: &mut Kid, above: usize, other: &Kid) -> Option<Kid> {
    let Node::Branch(kids) = Arc::make_mut(&mut kid.node) else {
        unreachable!("a node that stands above another is a branch");
    };
    if above == 1 {
        kids.push(other.clone());
    } else if let Some(last) = kids.last_mut()
        && let Some(sibling) = append_node(last, above - 1, other)
    {
        kids.push(sibling);
    }
    let split = (kids.len() > MAX_KIDS).then(|| Kid::branch(kids.split_off(kids.len() / 2)));
    kid.bytes = kids.iter().map(|k| k.bytes).sum();
    kid.breaks = kids.iter().map(|k| k.breaks).sum();
    split
}

/// Removes `start..end` (offsets within this node), which never covers the
/// whole node: the caller drops wholly covered children itself.
fn delete_range(kid: &mut Kid, start: usize, end: usize) {
    match Arc::make_mut(&mut kid.node) {
        Node::Leaf(text) => {
            text.replace_range(start..end, "");
            kid.bytes = text.len();
            kid.breaks = count_breaks(text.as_bytes());
        }
        Node::Branch(kids) => {
            let mut i = 0;
            let mut child_start = 0;
            let mut first_touched = None;
            while i < kids.len() && child_start < end {
                let child_end = child_start + kids[i].bytes;
                if child_end <= start {
                    i += 1;
                } else {
                    first_touched.get_or_insert(i);
                    if start <= child_start && child_end <= end {
                        kids.remove(i);
                    } else {
                        delete_range(
                            &mut kids[i],
                            start.max(child_start) - child_start,
                            end.min(child_end) - child_start,
                        );
                        i += 1;
                    }
                }
                child_start = child_end;
            }
            if let Some(first) = first_touched {
                merge_small(kids, first.saturating_sub(1), i);
            }
            kid.bytes = kids.iter().map(|k| k.bytes).sum();
            kid.breaks = kids.iter().map(|k| k.breaks).sum();
        }
    }
}

/// After a deletion, joins undersized neighbours among `kids[from..=to]` so
/// that long runs of deletions do not leave a tree of crumbs.
fn merge_small(kids: &mut Vec<Kid>, from: usize, to: usize) {
    let mut i = from;
    let mut to = to;
    while i + 1 < kids.len() && i <= to {
        if !can_merge(&kids[i], &kids[i + 1]) {
            i += 1;
            continue;
        }
        let right = kids.remove(i + 1);
        to = to.saturating_sub(1);
        let left = &mut kids[i];
        match (Arc::make_mut(&mut left.node), &*right.node) {
            (Node::Leaf(a), Node::Leaf(b)) => a.push_str(b),
            (Node::Branch(a), Node::Branch(b)) => a.extend(b.iter().cloned()),
            _ => unreachable!("siblings sit at the same depth"),
        }
        left.bytes += right.bytes;
        left.breaks += right.breaks;
    }
}

fn can_merge(a: &Kid, b: &Kid) -> bool {
    match (&*a.node, &*b.node) {
        (Node::Leaf(_), Node::Leaf(_)) => {
            a.bytes + b.bytes <= MAX_LEAF && (a.bytes < MAX_LEAF / 4 || b.bytes < MAX_LEAF / 4)
        }
        (Node::Branch(x), Node::Branch(y)) => {
            x.len() + y.len() <= MAX_KIDS && (x.len() < MAX_KIDS / 4 || y.len() < MAX_KIDS / 4)
        }
        _ => false,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Small deterministic random number generator for the tests.
    pub struct Rng(pub u64);

    impl Rng {
        pub fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        pub fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }

    impl Rope {
        /// Checks every cached total against the text below it and that all
        /// leaves sit at the same depth. Returns that depth.
        fn check(&self) -> usize {
            fn walk(kid: &Kid, is_root: bool) -> usize {
                match &*kid.node {
                    Node::Leaf(text) => {
                        assert_eq!(kid.bytes, text.len());
                        assert_eq!(kid.breaks, count_breaks(text.as_bytes()));
                        assert!(is_root || !text.is_empty(), "empty leaf below the root");
                        assert!(text.len() <= MAX_LEAF + 4, "leaf of {} bytes", text.len());
                        0
                    }
                    Node::Branch(kids) => {
                        assert!(!kids.is_empty(), "branch without children");
                        assert!(kids.len() <= MAX_KIDS);
                        assert!(!is_root || kids.len() > 1, "root with a single child");
                        assert_eq!(kid.bytes, kids.iter().map(|k| k.bytes).sum::<usize>());
                        assert_eq!(kid.breaks, kids.iter().map(|k| k.breaks).sum::<usize>());
                        let depths: Vec<usize> = kids.iter().map(|k| walk(k, false)).collect();
                        assert!(
                            depths.iter().all(|&d| d == depths[0]),
                            "uneven depths {depths:?}"
                        );
                        depths[0] + 1
                    }
                }
            }
            walk(&self.root, true)
        }

        fn leaf_count(&self) -> usize {
            fn walk(kid: &Kid) -> usize {
                match &*kid.node {
                    Node::Leaf(_) => 1,
                    Node::Branch(kids) => kids.iter().map(walk).sum(),
                }
            }
            walk(&self.root)
        }
    }

    fn random_text(rng: &mut Rng, max_len: usize) -> String {
        const ALPHABET: [&str; 12] = [
            "a", "b", "c", " ", "\n", "\n", "\t", "é", "→", "𝄞", "x", "_",
        ];
        let n = rng.below(max_len + 1);
        (0..n)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect()
    }

    fn random_boundary(rng: &mut Rng, s: &str) -> usize {
        floor_boundary(s, rng.below(s.len() + 1))
    }

    fn assert_same(rope: &Rope, model: &str, rng: &mut Rng) {
        rope.check();
        assert_eq!(rope.len(), model.len());
        assert_eq!(rope.to_string(), model);
        let starts: Vec<usize> = std::iter::once(0)
            .chain(model.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        assert_eq!(rope.line_count(), starts.len());
        for _ in 0..20 {
            let line = rng.below(starts.len());
            assert_eq!(
                rope.line_to_byte(line),
                starts[line],
                "start of line {line}"
            );
            let end = starts.get(line + 1).map_or(model.len(), |next| next - 1);
            assert_eq!(rope.line_range(line), starts[line]..end);
            let at = random_boundary(rng, model);
            assert_eq!(
                rope.byte_to_line(at),
                model[..at].matches('\n').count(),
                "line of byte {at}"
            );
            assert_eq!(rope.char_at(at), model[at..].chars().next());
            assert_eq!(rope.char_before(at), model[..at].chars().next_back());
            let to = random_boundary(rng, model);
            let (a, b) = (at.min(to), at.max(to));
            assert_eq!(rope.slice(a..b), model[a..b]);
            // Bytes are read between any two places, also inside characters.
            let (a, b) = (rng.below(model.len() + 1), rng.below(model.len() + 1));
            let (a, b) = (a.min(b), a.max(b));
            let mut bytes = b"kept".to_vec();
            rope.read_bytes(a..b, &mut bytes);
            assert_eq!(bytes[4..], model.as_bytes()[a..b]);
            // What lies past the end is not there to be read.
            bytes.clear();
            rope.read_bytes(b..model.len() + 7, &mut bytes);
            assert_eq!(bytes, model.as_bytes()[b..]);
        }
        assert_eq!(rope.line_to_byte(starts.len()), model.len());
        let first = rng.below(starts.len() + 1);
        let mut lines = Vec::new();
        rope.each_line(first, |line| {
            lines.push(line.to_string());
            lines.len() < 40
        });
        let expected: Vec<&str> = model.split('\n').skip(first).take(40).collect();
        assert_eq!(lines, expected, "lines from {first}");
    }

    /// The length of what two strings share at the start, and of what the
    /// rest of them shares at the end.
    fn true_ends(a: &str, b: &str) -> (usize, usize) {
        let (a, b) = (a.as_bytes(), b.as_bytes());
        let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let (a, b) = (&a[start..], &b[start..]);
        let end = a
            .iter()
            .rev()
            .zip(b.iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        (start, end)
    }

    #[test]
    fn a_copy_is_the_same_rope_until_one_of_them_changes() {
        let mut rope = Rope::from_text(&"one line of text\n".repeat(5000));
        let copy = rope.clone();
        assert!(rope.same_as(&copy));
        assert_eq!(rope.common_ends(&copy), (rope.len(), 0));
        rope.insert(40_000, "x");
        assert!(!rope.same_as(&copy));
        assert_eq!(copy.common_ends(&rope), (40_000, copy.len() - 40_000));
        rope.delete(40_000..40_001);
        // The same text again, but no longer the same tree.
        assert!(!rope.same_as(&copy));
        assert_eq!(rope.to_string(), copy.to_string());
        let (start, end) = rope.common_ends(&copy);
        assert_eq!(start + end, rope.len());
    }

    #[test]
    fn the_ends_two_texts_share_are_found_after_any_edits() {
        for seed in 1..=4u64 {
            let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D));
            let mut model = random_text(&mut rng, 60_000);
            let mut rope = Rope::from_text(&model);
            for _ in 0..300 {
                let (before, before_model) = (rope.clone(), model.clone());
                // One edit most of the time, now and then several.
                let edits = if rng.below(5) == 0 {
                    1 + rng.below(4)
                } else {
                    1
                };
                for _ in 0..edits {
                    let a = random_boundary(&mut rng, &model);
                    if rng.below(2) == 0 {
                        let size = [3, 3, 200, 9000][rng.below(4)];
                        let text = random_text(&mut rng, size);
                        rope.insert(a, &text);
                        model.insert_str(a, &text);
                    } else {
                        let reach = [2, 2, 300, 20_000][rng.below(4)];
                        let b = floor_boundary(&model, (a + rng.below(reach)).min(model.len()));
                        rope.delete(a..b);
                        model.replace_range(a..b, "");
                    }
                }
                let (start, end) = before.common_ends(&rope);
                let (old, new) = (before_model.as_bytes(), model.as_bytes());
                assert!(start + end <= old.len().min(new.len()));
                assert_eq!(old[..start], new[..start]);
                assert_eq!(old[old.len() - end..], new[new.len() - end..]);
                // Never short of the most there is by more than a piece.
                let (most_start, most_end) = true_ends(&before_model, &model);
                assert!(
                    start + MAX_LEAF + 4 >= most_start,
                    "{start} of {most_start}"
                );
                let reachable = most_end.min(old.len().min(new.len()) - start);
                assert!(end + MAX_LEAF + 4 >= reachable, "{end} of {reachable}");
                // The other way round it is the same.
                assert_eq!(rope.common_ends(&before), (start, end));
            }
        }
    }

    #[test]
    fn empty_rope_is_one_empty_line() {
        let rope = Rope::new();
        assert_eq!((rope.len(), rope.line_count()), (0, 1));
        assert_eq!(rope.line_range(0), 0..0);
        assert_eq!(rope.char_at(0), None);
        assert_eq!(rope.char_before(0), None);
        assert_eq!(rope.to_string(), "");
    }

    #[test]
    fn lines_are_found_by_number_and_by_offset() {
        let rope = Rope::from_text("one\ntwo\n\nfour");
        assert_eq!(rope.line_count(), 4);
        assert_eq!(rope.line_range(0), 0..3);
        assert_eq!(rope.line_range(1), 4..7);
        assert_eq!(rope.line_range(2), 8..8);
        assert_eq!(rope.line_range(3), 9..13);
        assert_eq!(rope.byte_to_line(3), 0);
        assert_eq!(rope.byte_to_line(4), 1);
        assert_eq!(rope.byte_to_line(8), 2);
        assert_eq!(rope.byte_to_line(13), 3);
        // A trailing line break makes a final empty line.
        let rope = Rope::from_text("a\n");
        assert_eq!(rope.line_count(), 2);
        assert_eq!(rope.line_range(1), 2..2);
    }

    #[test]
    fn random_edits_match_a_plain_string() {
        for seed in 1..=6u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut model = random_text(&mut rng, 20_000);
            let mut rope = Rope::from_text(&model);
            assert_same(&rope, &model, &mut rng);
            for step in 0..600 {
                match rng.below(10) {
                    0..=4 => {
                        let at = random_boundary(&mut rng, &model);
                        let size = if rng.below(8) == 0 { 12_000 } else { 40 };
                        let text = random_text(&mut rng, size);
                        rope.insert(at, &text);
                        model.insert_str(at, &text);
                    }
                    _ => {
                        let a = random_boundary(&mut rng, &model);
                        let reach = if rng.below(6) == 0 { 30_000 } else { 60 };
                        let b = floor_boundary(&model, (a + rng.below(reach)).min(model.len()));
                        rope.delete(a..b);
                        model.replace_range(a..b, "");
                    }
                }
                if step % 20 == 0 {
                    assert_same(&rope, &model, &mut rng);
                }
            }
            assert_same(&rope, &model, &mut rng);
            rope.delete(0..rope.len());
            assert_same(&rope, "", &mut rng);
        }
    }

    #[test]
    fn typing_at_one_spot_keeps_the_tree_shallow() {
        let mut rope = Rope::new();
        let mut model = String::new();
        for i in 0..60_000 {
            let text = if i % 40 == 39 { "\n" } else { "x" };
            rope.insert(model.len() / 2, text);
            model.insert_str(model.len() / 2, text);
        }
        assert_eq!(rope.to_string(), model);
        assert!(rope.check() <= 2, "depth {}", rope.check());
    }

    #[test]
    fn deleting_most_of_a_text_does_not_leave_crumbs() {
        let text = "0123456789abcdef\n".repeat(40_000);
        let mut rope = Rope::from_text(&text);
        let mut model = text.clone();
        let mut rng = Rng(77);
        // Punch holes everywhere until a tenth is left.
        while model.len() > text.len() / 10 {
            let a = rng.below(model.len());
            let b = (a + 1 + rng.below(3000)).min(model.len());
            rope.delete(a..b);
            model.replace_range(a..b, "");
        }
        assert_same(&rope, &model, &mut rng);
        let leaves = rope.leaf_count();
        assert!(
            leaves * (MAX_LEAF / 8) <= model.len().max(MAX_LEAF),
            "{leaves} leaves for {} bytes",
            model.len()
        );
    }

    #[test]
    fn a_clone_is_a_snapshot() {
        let mut rope = Rope::from_text(&"line of text\n".repeat(5000));
        let before = rope.clone();
        let original = before.to_string();
        rope.insert(1000, "changed");
        rope.delete(30_000..42_000);
        assert_eq!(before.to_string(), original);
        assert_ne!(rope.to_string(), original);
        before.check();
        rope.check();
    }

    /// The pieces of `rope` that are the very pieces of `other`.
    fn shared_leaves(rope: &Rope, other: &Rope) -> usize {
        fn leaves<'a>(kid: &'a Kid, out: &mut Vec<&'a Arc<Node>>) {
            match &*kid.node {
                Node::Leaf(_) => out.push(&kid.node),
                Node::Branch(kids) => kids.iter().for_each(|kid| leaves(kid, out)),
            }
        }
        let (mut ours, mut theirs) = (Vec::new(), Vec::new());
        leaves(&rope.root, &mut ours);
        leaves(&other.root, &mut theirs);
        let theirs: std::collections::HashSet<_> = theirs.into_iter().map(Arc::as_ptr).collect();
        ours.into_iter()
            .filter(|leaf| theirs.contains(&Arc::as_ptr(leaf)))
            .count()
    }

    #[test]
    fn a_text_is_built_from_stretches_of_another_and_new_pieces() {
        for seed in 1..=150u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let size = [0, 30, 3000, 40_000][rng.below(4)];
            let old_text = random_text(&mut rng, size);
            let mut old = Rope::from_text(&old_text);
            // Not only as it was built: with pieces of every size.
            let mut old_model = old_text.clone();
            for _ in 0..rng.below(20) {
                let at = random_boundary(&mut rng, &old_model);
                let put = random_text(&mut rng, 300);
                old.insert(at, &put);
                old_model.insert_str(at, &put);
            }
            // Changes in order, none across another: few and far
            // between, or many.
            let gap = [5, 200, 20_000][rng.below(3)];
            let mut builder = Builder::new();
            let mut model = String::new();
            let mut at = 0;
            let mut changes = 0;
            while at < old_model.len() && rng.below(50) > 0 {
                let start = floor_boundary(&old_model, (at + rng.below(gap)).min(old_model.len()));
                let end = floor_boundary(&old_model, (start + rng.below(9)).min(old_model.len()));
                let most = [0, 3, 3, 6000][rng.below(4)];
                let put = random_text(&mut rng, most);
                builder.push_rope(&old, at..start);
                builder.push_str(&put);
                model.push_str(&old_model[at..start]);
                model.push_str(&put);
                assert_eq!(builder.len(), model.len());
                at = end;
                changes += 1;
            }
            builder.push_rope(&old, at..old_model.len());
            model.push_str(&old_model[at..]);
            let mut built = builder.finish();
            assert_same(&built, &model, &mut rng);
            assert_eq!(old.to_string(), old_model, "the old text is as it was");
            // What did not change is not there twice, and the two texts
            // are told apart by what they share.
            let pieces = old.leaf_count();
            if changes <= 3 && pieces > 12 {
                let shared = shared_leaves(&built, &old);
                assert!(shared + 3 * changes + 2 >= pieces, "{shared} of {pieces}");
            }
            let (start, end) = old.common_ends(&built);
            assert_eq!(old_model.as_bytes()[..start], model.as_bytes()[..start]);
            assert_eq!(
                old_model.as_bytes()[old_model.len() - end..],
                model.as_bytes()[model.len() - end..]
            );
            // It is a text like any other.
            for _ in 0..10 {
                let (a, b) = (
                    random_boundary(&mut rng, &model),
                    random_boundary(&mut rng, &model),
                );
                let (a, b) = (a.min(b), a.max(b));
                let put = random_text(&mut rng, 20);
                built.delete(a..b);
                built.insert(a, &put);
                model.replace_range(a..b, &put);
            }
            assert_same(&built, &model, &mut rng);
        }
        // Long texts, whose trees are three nodes high, with changes
        // few and far between: whole branches go in as they are, between
        // pieces that are made new.
        for seed in 1..=8u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let old_model = random_text(&mut rng, 100).repeat(4000 + rng.below(8000));
            let mut old = Rope::from_text(&old_model);
            if seed % 2 == 0 {
                // Not as it was built: after edits that split and join.
                let at = floor_boundary(&old_model, old_model.len() / 3);
                old.insert(at, "x");
                old.delete(at..at + 1);
            }
            let (mut builder, mut model, mut at) = (Builder::new(), String::new(), 0);
            for _ in 0..rng.below(12) {
                let far = at + rng.below(old_model.len() / 4);
                let start = floor_boundary(&old_model, far.min(old_model.len()));
                let end = floor_boundary(&old_model, (start + rng.below(9)).min(old_model.len()));
                let put = random_text(&mut rng, 5);
                builder.push_rope(&old, at..start);
                builder.push_str(&put);
                model.push_str(&old_model[at..start]);
                model.push_str(&put);
                at = end;
            }
            builder.push_rope(&old, at..old_model.len());
            model.push_str(&old_model[at..]);
            assert!(builder.work() < 200_000, "seed {seed}: {}", builder.work());
            let mut built = builder.finish();
            assert_same(&built, &model, &mut rng);
            assert_eq!(old.to_string(), old_model);
            let middle = floor_boundary(&model, model.len() / 2);
            let seventh = floor_boundary(&model, model.len() / 7);
            built.insert(middle, "new text");
            built.delete(0..seventh);
            model.insert_str(middle, "new text");
            model.replace_range(0..seventh, "");
            assert_same(&built, &model, &mut rng);
        }
        // A change in a long text leaves all but a piece or two shared.
        let old = Rope::from_text(&"line of text\n".repeat(100_000));
        let mut builder = Builder::new();
        builder.push_rope(&old, 0..650_000);
        builder.push_str("new");
        builder.push_rope(&old, 650_004..old.len());
        // The parts before and after it were taken as branches: not
        // one piece at a time.
        assert!(builder.work() < 10_000, "{}", builder.work());
        let built = builder.finish();
        built.check();
        assert_eq!(built.len(), old.len() - 1);
        assert!(shared_leaves(&built, &old) + 2 >= old.leaf_count());
        let (start, end) = old.common_ends(&built);
        assert!(start > 640_000 && end > 640_000, "{start} {end}");
        assert!(builder_work_is_small(&old));
    }

    /// Taking a long text over whole costs next to nothing.
    fn builder_work_is_small(old: &Rope) -> bool {
        let mut builder = Builder::new();
        builder.push_rope(old, 0..old.len());
        builder.work() < old.len() / 50
    }

    #[test]
    fn texts_are_joined_end_to_end_whatever_their_sizes() {
        let mut rng = Rng(77);
        for _ in 0..60 {
            let mut rope = Rope::new();
            let mut model = String::new();
            // Pieces of a few bytes, of a few pieces and of a few
            // branches, in any order.
            for _ in 0..rng.below(12) + 1 {
                let size = [0, 5, 3000, 9000, 70_000, 400_000][rng.below(6)];
                let piece = random_text(&mut rng, size);
                let other = Rope::from_text(&piece);
                let before = rope.clone();
                rope.append(&other);
                assert_eq!(before.to_string(), model, "a copy stays as it was");
                model.push_str(&piece);
                assert_eq!(other.to_string(), piece);
            }
            assert_same(&rope, &model, &mut rng);
            // It is a text like any other afterwards.
            let at = random_boundary(&mut rng, &model);
            rope.insert(at, "new\n");
            model.insert_str(at, "new\n");
            let (a, b) = (
                random_boundary(&mut rng, &model),
                random_boundary(&mut rng, &model),
            );
            rope.delete(a.min(b)..a.max(b));
            model.replace_range(a.min(b)..a.max(b), "");
            assert_same(&rope, &model, &mut rng);
        }
    }

    #[test]
    fn a_text_joined_from_many_parts_stays_low() {
        // 2,000 parts of 100 KB: as low as the same text built at once,
        // or a level more, and never a level for every part.
        let part = "some ordinary line of text, neither long nor short\n".repeat(2000);
        let piece = Rope::from_text(&part);
        let mut rope = Rope::new();
        for _ in 0..2000 {
            rope.append(&piece);
        }
        assert_eq!(rope.len(), 2000 * part.len());
        assert_eq!(rope.line_count(), 2000 * 2000 + 1);
        let depth = rope.check();
        let whole = Rope::from_text(&part.repeat(40)).check();
        assert!(depth <= whole + 2, "{depth} levels against {whole}");
        let line = rope.line_range(3_999_999);
        assert_eq!(rope.slice(line), part.lines().last().unwrap());
    }

    /// Not part of the normal run: `cargo test --offline --release -- --ignored --nocapture big_text`.
    #[test]
    #[ignore = "timing run on a 300 MB text"]
    fn big_text_stays_quick() {
        use std::time::Instant;
        let line = "    let value = compute(index, &mut state); // some ordinary line of code\n";
        let text = line.repeat(300 * 1024 * 1024 / line.len());
        let t = Instant::now();
        let mut rope = Rope::from_text(&text);
        println!(
            "build {} MB, {} lines: {:?}",
            text.len() >> 20,
            rope.line_count(),
            t.elapsed()
        );
        drop(text);

        let mut rng = Rng(5);
        let t = Instant::now();
        for _ in 0..100_000 {
            let line = rng.below(rope.line_count());
            let at = rope.line_to_byte(line);
            rope.insert(at, "x");
        }
        let per_insert = t.elapsed() / 100_000;
        println!("insert one char at a random line: {per_insert:?} each");

        let t = Instant::now();
        for _ in 0..100_000 {
            let line = rng.below(rope.line_count());
            let range = rope.line_range(line);
            rope.delete(range.start..range.start + 1);
        }
        let per_delete = t.elapsed() / 100_000;
        println!("delete one char at a random line: {per_delete:?} each");

        let t = Instant::now();
        let mut total = 0;
        for _ in 0..100_000 {
            let line = rng.below(rope.line_count());
            total += rope.slice(rope.line_range(line)).len();
        }
        let per_line = t.elapsed() / 100_000;
        println!("fetch a random line: {per_line:?} each ({total} bytes read)");

        let t = Instant::now();
        let middle = rope.len() / 2;
        rope.delete(middle..middle + (64 << 20));
        println!("delete 64 MB from the middle: {:?}", t.elapsed());
        rope.check();

        assert!(
            per_insert.as_micros() < 200
                && per_delete.as_micros() < 200
                && per_line.as_micros() < 200
        );
    }
}
