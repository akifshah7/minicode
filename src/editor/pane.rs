//! The second view of a text. A window that is split in two shows the
//! text of a tab in both panes, and each pane has its own cursors and its
//! own scroll position. The editor's own `sels`, `top` and `left` are
//! those of the pane the keys go to; those of the other pane wait here,
//! as a `View`, and `flip` makes the two change places. Every command of
//! the editor therefore works in a split window as it does in a whole
//! one, without knowing of it.
//!
//! What waits has to stay on the text it is on while that text is edited
//! from the other pane. So nothing changes the text without saying what
//! exactly it did, as a `Change`: which stretches were replaced and by
//! how much, or which lines changed places. The view goes by that, and
//! never by comparing two texts, which cannot tell one of two equal lines
//! from the other. The changes of a step of undo are kept with the step,
//! so that undo and redo, which put a whole text back, take the view back
//! and forth over them just as exactly.
//!
//! Text that goes takes the places in it to one spot, and no change can
//! tell them apart again when undo brings the text back. So a step also
//! remembers both panes as it found them and as it left them: a pane that
//! is still as the step left it when the step is undone is again as the
//! step found it, and the same the other way round for redo.

use super::{Editor, Selection};
use crate::rope::Rope;
use std::ops::Range;

/// One stretch of a text replaced: `gone` bytes went from `at` on, and
/// `come` bytes stand there instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Put {
    pub at: usize,
    pub gone: usize,
    pub come: usize,
}

/// Two stretches of whole lines, one after the other, that changed
/// places: `first` bytes from `at` on and the `second` bytes after them,
/// each with the line break at its end. Where the second one ends the
/// text without a line break, `bare`, it counts as if it had one: the
/// line break that was between the two is between them still.
#[derive(Clone, Copy, Debug)]
pub(super) struct Swap {
    at: usize,
    first: usize,
    second: usize,
    bare: bool,
}

/// What was done to a text, as exactly as it takes to find any place of
/// the text before in the text after.
#[derive(Debug)]
pub(super) enum Change {
    /// Stretches replaced. They are in order, none reaches into the
    /// next, and all are places in the text as it was before any of
    /// them.
    Puts(Vec<Put>),
    /// `come` bytes put in at `at`, which belong after every place
    /// there: a copy of the last line under it, which starts with the
    /// line break that the line did not have.
    Under { at: usize, come: usize },
    /// Lines that changed places, in order and apart.
    Swaps(Vec<Swap>),
}

/// What a place goes with when the text changes right at it: a cursor
/// and the start of a selection with the character after them, the end
/// of a selection with the one before it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lean {
    After,
    Before,
}

impl Change {
    /// For `Puts`: by how much the text is longer after the first so
    /// many of them, from none to all.
    fn sums(&self) -> Vec<isize> {
        let Change::Puts(puts) = self else {
            return Vec::new();
        };
        let mut sum = 0;
        let mut sums = Vec::with_capacity(puts.len() + 1);
        sums.push(0);
        for put in puts {
            sum += put.come as isize - put.gone as isize;
            sums.push(sum);
        }
        sums
    }

    /// The change that takes the text back to what it was.
    fn undone(&self) -> Change {
        match self {
            Change::Puts(puts) => Change::Puts(
                puts.iter()
                    .zip(self.sums())
                    .map(|(put, before)| Put {
                        at: (put.at as isize + before) as usize,
                        gone: put.come,
                        come: put.gone,
                    })
                    .collect(),
            ),
            &Change::Under { at, come } => Change::Puts(vec![Put {
                at,
                gone: come,
                come: 0,
            }]),
            Change::Swaps(swaps) => Change::Swaps(
                swaps
                    .iter()
                    .map(|swap| Swap {
                        first: swap.second,
                        second: swap.first,
                        ..*swap
                    })
                    .collect(),
            ),
        }
    }

    /// Where the place `at` of the text before the change is in the text
    /// after it. `sums` is what `Change::sums` gives. A place inside a
    /// stretch that was replaced has the line and the column it had, as
    /// far as what took the place of the stretch has them, when `texts`
    /// are the text before and the text after; without them it is where
    /// the stretch started.
    fn carry(&self, sums: &[isize], at: usize, lean: Lean, texts: Option<(&Rope, &Rope)>) -> usize {
        match self {
            Change::Puts(puts) => {
                // The first stretch that the place is not wholly past.
                let first = puts.partition_point(|put| put.at + put.gone < at);
                let mut shift = sums[first];
                for put in &puts[first..] {
                    if put.at > at {
                        break;
                    }
                    let past = shift + put.come as isize - put.gone as isize;
                    if put.gone == 0 {
                        // Something put in right at the place.
                        if lean == Lean::After {
                            shift = past;
                        }
                    } else if at == put.at {
                        break;
                    } else if at == put.at + put.gone {
                        shift = past;
                    } else {
                        let start = (put.at as isize + shift) as usize;
                        return match texts {
                            Some((was, now)) => inside(put, start, at, was, now),
                            None => start,
                        };
                    }
                }
                (at as isize + shift) as usize
            }
            &Change::Under { at: under, come } => {
                if at > under {
                    at + come
                } else {
                    at
                }
            }
            Change::Swaps(swaps) => {
                // A place between two swaps is of the one that has the
                // character it goes with.
                let back = usize::from(lean == Lean::Before);
                let index = swaps.partition_point(|s| s.at + s.first + s.second < at + 1 - back);
                let Some(swap) = swaps.get(index).filter(|s| s.at + back <= at) else {
                    return at;
                };
                let moved = if at < swap.at + swap.first + back {
                    at + swap.second
                } else {
                    at - swap.first
                };
                let end = swap.at + swap.first + swap.second;
                moved.min(end - usize::from(swap.bare))
            }
        }
    }
}

/// What `changes` replace of a text of `len` bytes to make one of `now`
/// bytes, as the document asks for it: stretches of that text in order,
/// each as where it starts, how many bytes went and how many came.
fn stretches(changes: &[Change], len: usize, now: usize) -> Vec<(usize, usize, usize)> {
    let mut all = Vec::new();
    for (index, change) in changes.iter().enumerate() {
        match change {
            // Places in the text as it was, while nothing came before.
            Change::Puts(puts) if index == 0 => {
                all.extend(puts.iter().map(|put| (put.at, put.gone, put.come)));
            }
            // Whatever came before, this is put in after all of the text.
            &Change::Under { come, .. } => all.push((len, 0, come)),
            // Nothing puts a whole text in place by these. Should it one
            // day, all of the text counts as replaced.
            _ => {
                debug_assert!(false, "a whole text put in place by {change:?}");
                return vec![(0, len, now)];
            }
        }
    }
    all
}

/// Where the place `at` inside the stretch of `put` is in the text after:
/// in the line that is as many lines below the start of what was put in
/// as it was below the start of the stretch, and in its column. `start`
/// is where what was put in starts.
fn inside(put: &Put, start: usize, at: usize, was: &Rope, now: &Rope) -> usize {
    let line = was.byte_to_line(at);
    let col = at - was.line_to_byte(line);
    let down = line - was.byte_to_line(put.at);
    let end = start + put.come;
    let line = (now.byte_to_line(start) + down).min(now.byte_to_line(end));
    let span = now.line_range(line);
    now.floor_char((span.start + col).min(span.end))
        .clamp(start, end)
}

/// Adds `more` to the changes in `log`, which they follow. Letters typed
/// one after the other, and characters taken one after the other, are
/// one change: a run of typing is then as short in the log as a paste.
pub(super) fn join(log: &mut Vec<Change>, more: Vec<Change>) {
    for change in more {
        if let (Some(Change::Puts(last)), Change::Puts(next)) = (log.last_mut(), &change)
            && let ([last], [next]) = (last.as_mut_slice(), next.as_slice())
        {
            let typed = last.gone == 0 && next.gone == 0;
            let taken = last.come == 0 && next.come == 0;
            if typed && next.at == last.at + last.come {
                last.come += next.come;
                continue;
            }
            if taken && (next.at == last.at || next.at + next.gone == last.at) {
                last.at = next.at;
                last.gone += next.gone;
                continue;
            }
        }
        log.push(change);
    }
}

/// The cursors and the scroll position of a pane: of the one that does
/// not have the keys while it waits, and of either as a step of undo
/// remembers them.
#[derive(Clone, Debug)]
pub(super) struct View {
    sels: Vec<Selection>,
    main: usize,
    top: usize,
    left: usize,
}

impl View {
    /// After the text `was` became `now` by `changes`, one after the
    /// other: the cursors, if `cursors`, and the first line shown, if
    /// `scroll`, are on the text they were on. What is selected does not
    /// grow by what is put in at either end of it.
    fn follow(&mut self, changes: &[Change], was: &Rope, now: &Rope, cursors: bool, scroll: bool) {
        let sums: Vec<Vec<isize>> = changes.iter().map(Change::sums).collect();
        // Only of one change are the texts before and after it known.
        let texts = (changes.len() == 1).then_some((was, now));
        let moved = |at: usize, lean: Lean| {
            let at = changes
                .iter()
                .zip(&sums)
                .fold(at, |at, (change, sums)| change.carry(sums, at, lean, texts));
            debug_assert_eq!(now.floor_char(at), at);
            now.floor_char(at)
        };
        if cursors {
            for sel in &mut self.sels {
                let (start, end) = if sel.is_empty() {
                    let at = moved(sel.head, Lean::After);
                    (at, at)
                } else {
                    (
                        moved(sel.start(), Lean::After),
                        moved(sel.end(), Lean::Before),
                    )
                };
                let (anchor, head) = if sel.head >= sel.anchor {
                    (start, end)
                } else {
                    (end, start)
                };
                if (anchor, head) != (sel.anchor, sel.head) {
                    *sel = Selection {
                        anchor,
                        head,
                        goal: sel.goal,
                    };
                }
            }
            // Cursors that the change brought to one place are one.
            super::normalize(&mut self.sels, &mut self.main);
        }
        if scroll {
            // The first line shown is still the line it was.
            self.top = now.byte_to_line(moved(was.line_to_byte(self.top), Lean::After));
        }
    }
}

impl Editor {
    /// Which pane `sels`, `top` and `left` belong to: 0 is the left one,
    /// and the only one of a window that is not split.
    pub fn pane(&self) -> usize {
        self.pane
    }

    fn view(&self) -> View {
        View {
            sels: self.sels.clone(),
            main: self.main,
            top: self.top,
            left: self.left,
        }
    }

    /// Both panes as they are, the left one first, if the text has been
    /// in both.
    pub(super) fn views(&self) -> Option<Box<[View; 2]>> {
        let other = self.other.clone()?;
        Some(Box::new(match self.pane {
            0 => [self.view(), other],
            _ => [other, self.view()],
        }))
    }

    /// The cursors and the scroll position of the other pane take the
    /// place of the ones here, which wait in their turn. A text that
    /// was never in the other pane starts there as it is here.
    pub fn flip(&mut self) {
        let here = self.view();
        let there = self.other.replace(here).unwrap_or_else(|| self.view());
        self.sels = there.sels;
        self.main = there.main;
        self.top = there.top;
        self.left = there.left;
        self.pane = 1 - self.pane;
    }

    /// Makes the cursors and the scroll position here those of `pane`.
    /// They change places with those that wait, as in `flip`; but a text
    /// that has been in one pane only, and is `alone` in `pane` now,
    /// has the one view still, which goes where the text is shown.
    pub fn show_in(&mut self, pane: usize, alone: bool) {
        if self.pane == pane {
        } else if alone && self.other.is_none() {
            self.pane = pane;
        } else {
            self.flip();
        }
    }

    /// The window is whole again: the view that is here is the only one.
    pub fn close_other(&mut self) {
        self.other = None;
        self.pane = 0;
    }

    /// Whether this text has a view waiting for the other pane.
    pub fn has_other(&self) -> bool {
        self.other.is_some()
    }

    /// The text as it is, for `changed`, if there is a view that will
    /// have to follow what is about to be done to it.
    fn was(&self) -> Option<Rope> {
        self.other.as_ref().map(|_| self.doc.text.clone())
    }

    /// The text was `was` and `changes` were made to it, one after the
    /// other: the view of the other pane goes with them, and they are
    /// noted for the step of undo that is being made.
    fn changed(&mut self, was: Option<Rope>, mut changes: Vec<Change>) {
        // They stay with the step of undo: no longer than they are.
        changes.retain_mut(|change| match change {
            Change::Puts(puts) => {
                puts.shrink_to_fit();
                !puts.is_empty()
            }
            Change::Under { come, .. } => *come > 0,
            Change::Swaps(swaps) => !swaps.is_empty(),
        });
        if let (Some(other), Some(was)) = (&mut self.other, &was) {
            other.follow(&changes, was, &self.doc.text, true, true);
        }
        join(&mut self.log, changes);
    }

    /// Replaces each of the ranges in `edits` with the text beside it.
    /// The ranges are in order, none reaches into the next, and all are
    /// places in the text as it is now.
    pub(super) fn change_all(&mut self, edits: &[(Range<usize>, &str)]) {
        let was = self.was();
        // Last first, so that the places of the earlier ones stay good.
        for (range, text) in edits.iter().rev() {
            self.doc.replace(range.clone(), text);
        }
        let puts = edits
            .iter()
            .map(|(range, text)| Put {
                at: range.start,
                gone: range.len(),
                come: text.len(),
            })
            .filter(|put| put.gone + put.come > 0)
            .collect();
        self.changed(was, vec![Change::Puts(puts)]);
    }

    /// Replaces `range` of the text with `text`, which differs from it
    /// only by `puts`: places in the text as it is now, in order.
    pub(super) fn change_by(&mut self, range: Range<usize>, text: &str, puts: Vec<Put>) {
        let was = self.was();
        self.doc.replace(range, text);
        self.changed(was, vec![Change::Puts(puts)]);
    }

    /// Puts `text` in place of the whole text, from which `changes`
    /// make it, one after the other.
    pub(super) fn change_whole(&mut self, text: Rope, changes: Vec<Change>) {
        let was = self.was();
        let (len, now) = (self.doc.text.len(), text.len());
        self.doc.set_text(text, || stretches(&changes, len, now));
        self.changed(was, changes);
    }

    /// The lines of `first` and the lines of `second` change places:
    /// two stretches of whole lines without the line break after them,
    /// with one line break between them. Only the shorter of the two is
    /// taken out and put in again.
    pub(super) fn swap(&mut self, first: Range<usize>, second: Range<usize>) {
        debug_assert_eq!(first.end + 1, second.start);
        let was = self.was();
        let bare = second.end == self.doc.text.len();
        if second.len() <= first.len() {
            let lines = self.doc.text.slice(second.clone());
            self.doc.replace(first.end..second.end, "");
            self.doc
                .replace(first.start..first.start, &format!("{lines}\n"));
        } else {
            let lines = self.doc.text.slice(first.clone());
            self.doc
                .replace(second.end..second.end, &format!("\n{lines}"));
            self.doc.replace(first.start..second.start, "");
        }
        let swap = Swap {
            at: first.start,
            first: first.len() + 1,
            second: second.len() + 1,
            bare,
        };
        self.changed(was, vec![Change::Swaps(vec![swap])]);
    }

    /// Undo or redo has put another text in place of `was`: the one
    /// before the changes in `log` if `back`, and else the one after
    /// them. The view of the other pane goes over them with the text.
    /// `left` is both panes as they were when the text was last on this
    /// side of the changes, and `found` as they were on the other side:
    /// what is still as it was left is again as it was found, which
    /// takes it back into text that had gone.
    pub(super) fn crossed(
        &mut self,
        log: &[Change],
        back: bool,
        left: &Option<Box<[View; 2]>>,
        found: &Option<Box<[View; 2]>>,
        was: &Rope,
    ) {
        let seat = 1 - self.pane;
        let Some(other) = &mut self.other else {
            return;
        };
        let (mut cursors, mut scroll) = (true, true);
        if let (Some(left), Some(found)) = (left, found) {
            let (left, found) = (&left[seat], &found[seat]);
            if (&other.sels, other.main) == (&left.sels, left.main) {
                other.sels = found.sels.clone();
                other.main = found.main;
                cursors = false;
            }
            if (other.top, other.left) == (left.top, left.left) {
                other.top = found.top;
                other.left = found.left;
                scroll = false;
            }
        }
        if cursors || scroll {
            let undone: Vec<Change>;
            let changes = if back {
                undone = log.iter().rev().map(Change::undone).collect();
                &undone
            } else {
                log
            };
            other.follow(changes, was, &self.doc.text, cursors, scroll);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use crate::rope::tests::Rng;

    fn editor(text: &str) -> Editor {
        let mut ed = Editor::new(Document::from_bytes(text.as_bytes().to_vec()));
        ed.rows = 10;
        ed.cols = 40;
        ed
    }

    fn text(ed: &Editor) -> String {
        ed.doc.text.to_string()
    }

    /// The heads of the cursors, as line and column from 0.
    fn heads(ed: &Editor) -> Vec<(usize, usize)> {
        ed.sels.iter().map(|sel| ed.line_col(sel.head)).collect()
    }

    fn lines(count: usize) -> String {
        (1..=count).map(|n| format!("line {n}\n")).collect()
    }

    #[test]
    fn a_text_starts_in_the_other_pane_as_it_is_in_this_one() {
        let mut ed = editor(&lines(50));
        ed.select(30, 34);
        ed.scroll_to(3, 0);
        assert_eq!((ed.pane(), ed.has_other()), (0, false));
        ed.flip();
        assert_eq!((ed.pane(), ed.has_other()), (1, true));
        assert_eq!((ed.cursor().range(), ed.top), (30..34, 3));
        ed.flip();
        assert_eq!(ed.pane(), 0);
        assert_eq!((ed.cursor().range(), ed.top), (30..34, 3));
    }

    #[test]
    fn each_pane_has_its_own_cursors_and_its_own_scroll_position() {
        let mut ed = editor(&lines(50));
        ed.flip();
        ed.select(100, 100);
        ed.select_beside(&ed.sels.clone(), 200, 204);
        ed.scroll_to(20, 0);
        ed.flip();
        assert_eq!((ed.sels.len(), ed.cursor().head, ed.top), (1, 0, 0));
        ed.select(7, 7);
        ed.flip();
        assert_eq!(ed.sels.len(), 2);
        assert_eq!((ed.cursor().range(), ed.top), (200..204, 20));
        ed.close_other();
        assert_eq!((ed.pane(), ed.has_other()), (0, false));
        assert_eq!((ed.cursor().range(), ed.top), (200..204, 20));
    }

    #[test]
    fn the_other_pane_stays_with_its_text_while_this_one_is_edited() {
        let mut ed = editor(&lines(50));
        // The other pane shows from line 21 on, its cursor after "line"
        // in line 31 and line 32 selected.
        ed.flip();
        let (at, from) = (ed.offset_at(30, 4), ed.offset_at(31, 0));
        ed.select(at, at);
        ed.select_beside(&ed.sels.clone(), from, from + 7);
        ed.scroll_to(20, 0);
        ed.flip();

        // Two lines more above, and a few letters.
        ed.select(0, 0);
        ed.type_text("one");
        ed.newline();
        ed.newline();
        ed.flip();
        assert_eq!(ed.top, 22);
        assert_eq!(heads(&ed), [(32, 4), (33, 7)]);
        assert_eq!(ed.selected_text().as_deref(), Some("line 32"));
        ed.flip();

        // What is typed below it leaves it alone.
        let end = ed.doc.text.len();
        ed.select(end, end);
        ed.type_text("the end");
        ed.flip();
        assert_eq!((ed.top, heads(&ed)), (22, vec![(32, 4), (33, 7)]));
        ed.flip();

        // Lines taken away above it, and letters before it in its line.
        ed.select(0, ed.offset_at(12, 0));
        ed.delete_selected();
        let before = ed.offset_at(20, 0);
        ed.select(before, before);
        ed.type_text("    ");
        ed.flip();
        assert_eq!((ed.top, heads(&ed)), (10, vec![(20, 8), (21, 7)]));
        assert_eq!(ed.selected_text().as_deref(), Some("line 32"));
    }

    #[test]
    fn what_is_typed_at_several_cursors_moves_a_cursor_between_them_as_it_should() {
        let mut ed = editor("aaa bbb ccc\nddd eee fff\n");
        ed.flip();
        ed.select(5, 5);
        ed.flip();
        // Cursors before `aaa`, before `bbb` and before `ccc`; the other
        // pane's cursor is inside `bbb`.
        ed.select(0, 0);
        ed.select_beside(&ed.sels.clone(), 4, 4);
        ed.select_beside(&ed.sels.clone(), 8, 8);
        ed.type_text("x");
        ed.type_text("y");
        ed.newline();
        assert_eq!(text(&ed), "xy\naaa xy\nbbb xy\nccc\nddd eee fff\n");
        ed.flip();
        assert_eq!(heads(&ed), [(2, 1)]);
        ed.type_text("|");
        assert_eq!(text(&ed), "xy\naaa xy\nb|bb xy\nccc\nddd eee fff\n");
    }

    #[test]
    fn a_run_of_typing_at_several_cursors_is_taken_back_a_key_at_a_time() {
        let mut ed = editor("aaa bbb ccc\n");
        ed.flip();
        ed.flip();
        ed.select(0, 0);
        ed.select_beside(&ed.sels.clone(), 4, 4);
        ed.select_beside(&ed.sels.clone(), 8, 8);
        // One step of undo, and three changes of three places each.
        ed.type_text("x");
        ed.type_text("y");
        ed.type_text("z");
        assert_eq!(text(&ed), "xyzaaa xyzbbb xyzccc\n");
        // Only now is the cursor of the other pane put before `bbb`,
        // right after what was typed, so that it has to go by the
        // changes; and it is keeping a column, as no step left it.
        ed.flip();
        ed.select(10, 10);
        ed.sels[0].goal = Some(1);
        ed.flip();
        assert!(ed.undo());
        assert_eq!(text(&ed), "aaa bbb ccc\n");
        ed.flip();
        assert_eq!(heads(&ed), [(0, 4)]);
        ed.sels[0].goal = Some(2);
        ed.flip();
        assert!(ed.redo());
        ed.flip();
        assert_eq!(heads(&ed), [(0, 10)]);
    }

    /// The stretches by which `new` differs from `old` when every `from`
    /// in `old` became `to`.
    fn puts_of(old: &str, from: &str, to: &str) -> Vec<Put> {
        old.match_indices(from)
            .map(|(at, _)| Put {
                at,
                gone: from.len(),
                come: to.len(),
            })
            .collect()
    }

    /// Replaces every `from` in the text with `to`, as replacing every
    /// hit of a search does.
    fn replace_every(ed: &mut Editor, from: &str, to: &str) {
        let old = text(ed);
        let new = Rope::from_text(&old.replace(from, to));
        ed.replace_text(new, 0, puts_of(&old, from, to));
    }

    #[test]
    fn a_text_put_in_place_of_the_whole_is_followed_by_what_was_changed() {
        let mut ed = editor(&lines(40));
        ed.flip();
        let at = ed.offset_at(30, 2);
        ed.select(at, at);
        ed.scroll_to(25, 0);
        ed.flip();

        // Undo and redo put a whole text back.
        ed.select(0, 0);
        ed.type_text("abc");
        ed.newline();
        ed.undo();
        ed.undo();
        ed.flip();
        assert_eq!((ed.top, heads(&ed)), (25, vec![(30, 2)]));
        ed.flip();
        ed.redo();
        ed.redo();
        ed.flip();
        assert_eq!((ed.top, heads(&ed)), (26, vec![(31, 2)]));
        ed.flip();

        // Copying a line makes a new text out of the old one.
        ed.duplicate_lines();
        ed.flip();
        assert_eq!((ed.top, heads(&ed)), (27, vec![(32, 2)]));
        ed.flip();

        // And so does replacing every hit of a search: here every line
        // is one character longer, the cursor's line too, after it.
        replace_every(&mut ed, "line", "lines");
        ed.flip();
        assert_eq!((ed.top, heads(&ed)), (27, vec![(32, 2)]));
        ed.type_text("!");
        assert_eq!(text(&ed).lines().nth(32), Some("li!nes 31"));
    }

    /// A text in which most lines are the same, as nothing but what was
    /// done to it can tell where it was done.
    const BOARD: &str = "top\n........\n........\n........\n........\nPPPPPPPP\nend\n";

    #[test]
    fn a_line_put_in_among_equal_lines_and_taken_back_leaves_the_other_pane_on_its_line() {
        let mut ed = editor(BOARD);
        // The other pane: its cursor in the last line of dots.
        ed.flip();
        let at = ed.offset_at(4, 3);
        ed.select(at, at);
        ed.flip();
        // One more such line above the first of them.
        let first = ed.offset_at(1, 0);
        ed.select(first, first);
        ed.insert_lines("........\n", &[]);
        ed.flip();
        assert_eq!(heads(&ed), [(5, 3)]);
        ed.flip();
        ed.undo();
        ed.flip();
        assert_eq!(heads(&ed), [(4, 3)]);
        ed.flip();
        ed.redo();
        ed.flip();
        assert_eq!(heads(&ed), [(5, 3)]);

        // The same with the cursor of the other pane put somewhere else
        // after the line went in, so that it is not where the step left
        // it: in the line after the dots, which undo takes a line up.
        let at = ed.offset_at(6, 2);
        ed.select(at, at);
        ed.flip();
        ed.undo();
        ed.flip();
        assert_eq!(heads(&ed), [(5, 2)]);
        ed.type_text("|");
        assert_eq!(text(&ed).lines().nth(5), Some("PP|PPPPPP"));
    }

    #[test]
    fn a_copy_of_a_line_goes_in_under_it_for_the_other_pane_too() {
        let mut ed = editor(BOARD);
        // Cursors of the other pane at the end of the second line of
        // dots, at the start of the third, and at the end of the text.
        ed.flip();
        let (end, start, last) = (ed.offset_at(2, 8), ed.offset_at(3, 0), ed.doc.text.len());
        ed.select(end, end);
        ed.select_beside(&ed.sels.clone(), start, start);
        ed.select_beside(&ed.sels.clone(), last, last);
        ed.flip();
        let at = ed.offset_at(2, 4);
        ed.select(at, at);
        ed.duplicate_lines();
        ed.flip();
        assert_eq!(heads(&ed), [(2, 8), (4, 0), (8, 0)]);
        ed.flip();
        ed.undo();
        ed.flip();
        assert_eq!(heads(&ed), [(2, 8), (3, 0), (7, 0)]);

        // A last line without a line break: its copy starts with one,
        // and a cursor at the end of the line is not in the copy.
        let mut ed = editor("one\ntwo");
        ed.flip();
        ed.select(7, 7);
        ed.select_beside(&ed.sels.clone(), 4, 7);
        ed.flip();
        ed.select(5, 5);
        ed.duplicate_lines();
        assert_eq!(text(&ed), "one\ntwo\ntwo");
        ed.flip();
        assert_eq!(heads(&ed), [(1, 3)]);
        assert_eq!(ed.cursor().range(), 4..7);
    }

    #[test]
    fn lines_that_are_moved_take_the_cursors_of_the_other_pane_with_them() {
        let mut ed = editor("one\ntwo\nthree\nfour");
        // The other pane: a cursor in `two`, all of the line `three`
        // selected with its line break, and a cursor at the end.
        ed.flip();
        ed.select(5, 5);
        ed.select_beside(&ed.sels.clone(), 8, 14);
        ed.select_beside(&ed.sels.clone(), 18, 18);
        ed.flip();
        // `three` goes down past `four`, and is the last line.
        ed.select(10, 10);
        assert!(ed.move_lines(true));
        assert_eq!(text(&ed), "one\ntwo\nfour\nthree");
        ed.flip();
        assert_eq!(heads(&ed), [(1, 1), (2, 4), (3, 5)]);
        assert_eq!(ed.sels[2].range(), 13..18);
        ed.flip();
        // And up again past `four` and `two`.
        assert!(ed.move_lines(false));
        assert!(ed.move_lines(false));
        assert_eq!(text(&ed), "one\nthree\ntwo\nfour");
        ed.flip();
        // At the end of the text there was no line break to select.
        assert_eq!(heads(&ed), [(1, 5), (2, 1), (3, 4)]);
        assert_eq!(ed.sels[0].range(), 4..9);
        ed.flip();
        for _ in 0..3 {
            ed.undo();
        }
        ed.flip();
        assert_eq!(heads(&ed), [(1, 1), (3, 0), (3, 4)]);
        assert_eq!(ed.sels[1].range(), 8..14);
    }

    #[test]
    fn text_that_undo_brings_back_has_the_other_pane_where_it_was_in_it() {
        let mut ed = editor(&lines(60));
        // The other pane shows from line 31 on, with a cursor in line
        // 36 and a word selected in line 41.
        ed.flip();
        let (at, from) = (ed.offset_at(35, 3), ed.offset_at(40, 0));
        ed.select(at, at);
        ed.select_beside(&ed.sels.clone(), from, from + 4);
        ed.scroll_to(30, 0);
        let there = (ed.sels.clone(), ed.top);
        ed.flip();

        // All of that goes, and more is typed where it was.
        ed.select(ed.offset_at(20, 0), ed.offset_at(50, 0));
        ed.delete_selected();
        ed.type_text("gone");
        ed.flip();
        assert_eq!((heads(&ed), ed.top), (vec![(20, 4)], 20));
        ed.flip();
        ed.undo();
        ed.undo();
        ed.flip();
        assert_eq!((ed.sels.clone(), ed.top), there);
        ed.flip();

        // Taken back from the other pane, the steps have its cursor, as
        // the steps of undo always have the cursor of whoever takes them
        // back; and the pane that made them is as it was before them.
        let here = (ed.sels.clone(), ed.top);
        ed.redo();
        ed.redo();
        ed.flip();
        assert_eq!((heads(&ed), ed.top), (vec![(20, 4)], 20));
        ed.undo();
        ed.undo();
        assert_eq!(ed.sels, here.0);
        ed.flip();
        assert_eq!((ed.sels.clone(), ed.top), here);
    }

    #[test]
    fn lines_that_are_indented_or_made_comments_keep_the_other_pane_on_its_characters() {
        let mut ed = editor("fn main() {\n    one();\n    two();\n}\n");
        ed.doc.path = Some("main.rs".into());
        // The other pane: a cursor before `one`, `two` selected.
        ed.flip();
        ed.select(16, 16);
        ed.select_beside(&ed.sels.clone(), 27, 30);
        ed.flip();
        let marked = |ed: &mut Editor| {
            ed.flip();
            let (at, range) = (ed.sels[0].head, ed.sels[1].range());
            let text = text(ed);
            ed.flip();
            (text[at..].starts_with("one"), text[range].to_string())
        };
        ed.select(14, 28);
        ed.indent();
        assert_eq!(marked(&mut ed), (true, "two".to_string()));
        assert!(ed.toggle_comment());
        assert_eq!(
            text(&ed),
            "fn main() {\n        // one();\n        // two();\n}\n"
        );
        assert_eq!(marked(&mut ed), (true, "two".to_string()));
        ed.outdent();
        assert_eq!(marked(&mut ed), (true, "two".to_string()));
        // Back over all three with the other pane's cursors moved since:
        // they go by what each step changed.
        ed.flip();
        let sels = ed.sels.clone();
        ed.select(0, 0);
        ed.flip();
        ed.flip();
        ed.sels = sels;
        ed.flip();
        for _ in 0..3 {
            ed.undo();
            assert_eq!(marked(&mut ed), (true, "two".to_string()));
        }
        assert_eq!(text(&ed), "fn main() {\n    one();\n    two();\n}\n");
    }

    #[test]
    fn cursors_of_the_other_pane_that_come_to_one_place_are_one() {
        let mut ed = editor("one two three four\n");
        ed.flip();
        ed.select(5, 5);
        ed.select_beside(&ed.sels.clone(), 9, 9);
        ed.select_beside(&ed.sels.clone(), 16, 16);
        ed.flip();
        ed.select(4, 14);
        ed.delete_selected();
        assert_eq!(text(&ed), "one four\n");
        ed.flip();
        assert_eq!(heads(&ed), [(0, 4), (0, 6)]);
        ed.type_text("-");
        assert_eq!(text(&ed), "one -fo-ur\n");
    }

    /// A text of lines of letters, some of two bytes, with `§` at one
    /// place and `¤` at the start of one line.
    fn marked_text(rng: &mut Rng) -> String {
        let mut text = String::new();
        let lines = 5 + rng.below(60);
        let (top, marked) = (rng.below(lines), rng.below(lines));
        for line in 0..lines {
            if line == top {
                text.push('¤');
            }
            let letters = rng.below(30);
            let mark = rng.below(letters + 1);
            for at in 0..=letters {
                if line == marked && at == mark {
                    text.push('§');
                }
                if at < letters {
                    text.push(['a', 'b', ' ', 'é', 'z'][rng.below(5)]);
                }
            }
            text.push('\n');
        }
        text
    }

    /// Checks that the other pane's cursor is before the `§` and that
    /// its first line starts with `¤`.
    fn on_its_marks(ed: &mut Editor, said: &str) {
        let here = (ed.sels.clone(), ed.top);
        ed.flip();
        let now = text(ed);
        assert_eq!(ed.sels.len(), 1, "{said}");
        let head = ed.cursor().head;
        assert!(
            now[head..].starts_with('§'),
            "{said}: the cursor is at {head} in {now:?}"
        );
        let top = ed.doc.text.line_to_byte(ed.top);
        assert!(
            now[top..].starts_with('¤'),
            "{said}: the first line is {} in {now:?}",
            ed.top
        );
        // Looking at the other pane changes nothing here.
        ed.flip();
        assert_eq!((ed.sels.clone(), ed.top), here, "{said}");
    }

    /// One edit somewhere in the text that leaves the `§` and the `¤`
    /// in it, and the `¤` at the start of its line.
    fn edit_beside_the_marks(ed: &mut Editor, rng: &mut Rng) {
        let now = text(ed);
        let mut at = rng.below(now.len() + 1);
        while !now.is_char_boundary(at) {
            at -= 1;
        }
        // The line that is the first of the other pane stays one line:
        // nothing is typed into it, and nothing takes the line break
        // before it.
        let first = now.find('¤').unwrap();
        if at >= first && !now[first..at].contains('\n') {
            at = match now[..first].chars().next_back() {
                Some(before) => first - before.len_utf8(),
                None => now.len(),
            };
            if at >= first && !now[first..at].contains('\n') {
                return;
            }
        }
        ed.select(at, at);
        let marks = ['§', '¤'];
        let (before, after) = (now[..at].chars().next_back(), now[at..].chars().next());
        let typed = |ed: &mut Editor, rng: &mut Rng| {
            ed.type_text(["x", "é", "ab", " "][rng.below(4)]);
        };
        // A second `§` or `¤` would be one that undo can take away.
        let line = now[..at].rfind('\n').map_or(0, |b| b + 1);
        let line_end = now[at..].find('\n').map_or(now.len(), |b| at + b);
        match rng.below(16) {
            0 | 1 => typed(ed, rng),
            // A run of typing, and a run of Backspaces, are one step.
            2 => {
                for _ in 0..3 {
                    typed(ed, rng);
                }
                ed.backspace();
                ed.backspace();
            }
            3 => ed.newline(),
            4 if before.is_some_and(|c| !marks.contains(&c)) => ed.backspace(),
            5 if after.is_some_and(|c| !marks.contains(&c)) && !now[at..].starts_with("\n¤") => {
                ed.delete_forward()
            }
            6 if !now[line..line_end].contains(marks) => ed.duplicate_lines(),
            7 | 8 => {
                ed.undo();
            }
            9 => {
                ed.redo();
            }
            10 => {
                ed.move_lines(rng.below(2) == 0);
            }
            11 => ed.indent(),
            12 => ed.outdent(),
            13 => replace_every(
                ed,
                ["a", "b ", "z"][rng.below(3)],
                ["éé", "", "za"][rng.below(3)],
            ),
            14 => ed.insert_lines("a line\nand another\n", &[]),
            _ => ed.insert("pasted\ntext"),
        }
    }

    #[test]
    fn the_other_pane_is_where_it_was_in_the_text_after_any_edits_here() {
        let mut rng = Rng(0x5EED_0FA2_0B1E_C7ED);
        for round in 0..300 {
            let mut ed = editor(&marked_text(&mut rng));
            let start = text(&ed);
            // The other pane: its cursor before the `§`, its first line
            // the one that starts with `¤`.
            ed.flip();
            let at = start.find('§').unwrap();
            ed.select(at, at);
            ed.top = ed.doc.text.byte_to_line(start.find('¤').unwrap());
            ed.flip();
            for step in 0..60 {
                edit_beside_the_marks(&mut ed, &mut rng);
                on_its_marks(&mut ed, &format!("round {round}, step {step}"));
            }
        }
    }

    #[test]
    fn a_pane_that_was_moved_since_goes_back_over_the_steps_by_what_they_changed() {
        let mut rng = Rng(0x0B5E_55ED_CAFE_F00D);
        for round in 0..300 {
            let mut ed = editor(&marked_text(&mut rng));
            ed.flip();
            ed.flip();
            for _ in 0..1 + rng.below(25) {
                edit_beside_the_marks(&mut ed, &mut rng);
            }
            // Only now is the other pane put on the marks, and so that
            // it is not as any step left it or found it, even where one
            // left it in that very place: its cursor is keeping a
            // column, and it is scrolled sideways.
            let now = text(&ed);
            ed.flip();
            let at = now.find('§').unwrap();
            ed.select(at, at);
            ed.sels[0].goal = Some(7);
            ed.top = ed.doc.text.byte_to_line(now.find('¤').unwrap());
            ed.left = 3;
            ed.flip();
            let mut steps = 0;
            while ed.undo() {
                steps += 1;
                on_its_marks(&mut ed, &format!("round {round}, {steps} undone"));
            }
            // And forth again, moved once more.
            ed.flip();
            ed.sels[0].goal = Some(8);
            ed.left = 4;
            ed.flip();
            for step in 0..steps {
                assert!(ed.redo());
                on_its_marks(&mut ed, &format!("round {round}, {step} done again"));
            }
        }
    }

    #[test]
    fn undo_and_redo_take_the_other_pane_back_to_where_each_step_found_it_and_left_it() {
        let mut rng = Rng(0xFACE_0FF5_0123_4567);
        for round in 0..200 {
            let mut ed = editor(&marked_text(&mut rng));
            let place = |rng: &mut Rng, now: &str| {
                let mut at = rng.below(now.len() + 1);
                while !now.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            // Any cursors and selections in either pane.
            let scatter = |ed: &mut Editor, rng: &mut Rng| {
                let now = text(ed);
                let (a, b) = (place(rng, &now), place(rng, &now));
                ed.select(a, if rng.below(3) == 0 { b } else { a });
                for _ in 0..rng.below(4) {
                    let (a, b) = (place(rng, &now), place(rng, &now));
                    let kept = ed.sels.clone();
                    ed.select_beside(&kept, a, if rng.below(3) == 0 { b } else { a });
                }
            };
            ed.flip();
            scatter(&mut ed, &mut rng);
            ed.top = rng.below(ed.doc.text.line_count());
            ed.flip();
            // What the other pane is like after each step.
            let other = |ed: &mut Editor| {
                ed.flip();
                let seen = (ed.sels.clone(), ed.main, ed.top);
                ed.flip();
                seen
            };
            let mut seen = vec![other(&mut ed)];
            for _ in 0..1 + rng.below(20) {
                scatter(&mut ed, &mut rng);
                let version = ed.doc.version();
                // Anything at all, also what takes the text away from
                // under the other pane's cursors.
                match rng.below(13) {
                    0 | 1 => ed.type_text(["x", "é", "(", "\""][rng.below(4)]),
                    2 => ed.newline(),
                    3 => ed.backspace(),
                    4 => ed.delete_forward(),
                    5 => ed.duplicate_lines(),
                    6 => {
                        ed.move_lines(rng.below(2) == 0);
                    }
                    7 => ed.indent(),
                    8 => ed.outdent(),
                    9 => ed.delete_word_left(),
                    10 => replace_every(&mut ed, "a", "éé"),
                    11 => ed.delete_selected(),
                    _ => ed.insert("pasted\ntext"),
                }
                if ed.doc.version() != version {
                    seen.push(other(&mut ed));
                }
            }
            for (step, was) in seen.iter().enumerate().rev().skip(1) {
                assert!(ed.undo());
                assert_eq!(other(&mut ed), *was, "round {round}, undo to {step}");
            }
            assert!(!ed.undo());
            for (step, was) in seen.iter().enumerate().skip(1) {
                assert!(ed.redo());
                assert_eq!(other(&mut ed), *was, "round {round}, redo to {step}");
            }
        }
    }

    #[test]
    fn whatever_is_done_here_the_other_pane_has_cursors_that_are_places_in_the_text() {
        let mut rng = Rng(0x0DD_BA11_5EED_1234);
        for _ in 0..60 {
            let mut ed = editor(&marked_text(&mut rng));
            for _ in 0..80 {
                let now = text(&ed);
                let place = |rng: &mut Rng| {
                    let mut at = rng.below(now.len() + 1);
                    while !now.is_char_boundary(at) {
                        at -= 1;
                    }
                    at
                };
                let (a, b) = (place(&mut rng), place(&mut rng));
                ed.select(a, if rng.below(3) == 0 { b } else { a });
                for _ in 0..rng.below(3) {
                    let (a, b) = (place(&mut rng), place(&mut rng));
                    let kept = ed.sels.clone();
                    ed.select_beside(&kept, a, if rng.below(3) == 0 { b } else { a });
                }
                match rng.below(14) {
                    0 | 1 => ed.type_text(["x", "é", "(", "\""][rng.below(4)]),
                    2 => ed.newline(),
                    3 => ed.backspace(),
                    4 => ed.delete_forward(),
                    5 => ed.duplicate_lines(),
                    6 => {
                        ed.undo();
                    }
                    7 => {
                        ed.redo();
                    }
                    8 => {
                        ed.move_lines(rng.below(2) == 0);
                    }
                    9 => ed.indent(),
                    10 => ed.outdent(),
                    11 => ed.delete_word_left(),
                    12 => replace_every(&mut ed, "a", "éé"),
                    _ => ed.insert("pasted\ntext"),
                }
                if rng.below(3) > 0 {
                    continue;
                }
                // Now and then the other pane is looked at, and typed
                // into.
                ed.flip();
                let now = text(&ed);
                for pair in ed.sels.windows(2) {
                    assert!(pair[0].end() < pair[1].start());
                }
                for sel in &ed.sels {
                    assert!(now.is_char_boundary(sel.anchor) && now.is_char_boundary(sel.head));
                }
                assert!(ed.top < ed.doc.text.line_count());
                if rng.below(2) == 0 {
                    ed.type_text("y");
                }
            }
        }
    }
}
