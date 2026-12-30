//! The editor for text of many lines: a request's body, a script, a response. Only the lines in
//! view are shaped and painted (a uniform list), so a response of a few megabytes scrolls as a
//! short one does. Lines do not wrap: a long one scrolls sideways, by characters.
//!
//! A block in brackets folds into its first line (JSON and scripts): the lines of the list are
//! then the lines that are not hidden, and a row of it is not the line of the same number.
//!
//! The state ([`CodeEdit`]) knows nothing of the window; [`view`] draws it and wires the mouse
//! and the keyboard for an editor that lives somewhere in the [`Workspace`].

// Shared with gcp-log-explorer as it is, or kept whole: not every part is used here.
#![allow(dead_code)]

use crate::app::{Run, Workspace};
use crate::scrollbar::Scrollbar;
use crate::theme::{self, Theme};
use crate::ui;
use gpui::{
    App, Bounds, ClipboardItem, Context, DispatchPhase, Div, FocusHandle, Font, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent, ScrollStrategy, SharedString, Stateful, TextAlign, TextRun,
    UniformListScrollHandle, Window, canvas, div, fill, point, prelude::*, px, size, uniform_list,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A line's height, and the text's size in it.
pub const LINE: f32 = 19.;
const SIZE: f32 = 12.;
/// The width of a character of the monospace font at `SIZE`, for what fits a line. The caret
/// and the mouse use the shaped text, not this.
const ADVANCE: f32 = 7.23;
const GUTTER: f32 = 50.;
/// The part of the gutter, after the number, where a block is folded.
const MARK: f32 = 14.;
/// Typing that pauses for less than this undoes as one step.
const RUN: Duration = Duration::from_millis(700);
/// Undo steps kept, and the size of text above which only a few are.
const HISTORY: usize = 200;
const LARGE: usize = 400_000;

/// A place in the text: the line, and the character in it.
pub type Pos = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Syntax {
    #[default]
    Plain,
    Json,
    Js,
    /// `Name: value` lines, as headers are written.
    Http,
}

/// What a key did.
#[derive(Debug, PartialEq)]
pub enum Did {
    /// Not the editor's key.
    Pass,
    Escape,
    Moved,
    Edited,
}

struct Snap {
    lines: Vec<String>,
    caret: Pos,
}

/// Where the text was drawn last: what turns a mouse position into a line and a character.
#[derive(Clone, Copy, Default)]
struct Area {
    left: Pixels,
    width: Pixels,
}

/// A folded block: the lines after `start`, up to `last`, are hidden.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fold {
    start: usize,
    last: usize,
    /// The last hidden line is the one that closes the block: it is shown after the first.
    closed: bool,
}

pub struct CodeEdit {
    lines: Vec<String>,
    /// By their first lines. One inside another stays, for when the outer one opens.
    folds: Vec<Fold>,
    caret: Pos,
    /// The other end of the selection; the caret when nothing is selected.
    anchor: Pos,
    /// The column the caret keeps while it moves up and down over shorter lines.
    wanted: Option<usize>,
    pub focus: FocusHandle,
    pub syntax: Syntax,
    pub read_only: bool,
    list: UniformListScrollHandle,
    bar: Scrollbar,
    /// The first character shown of every line.
    scroll: usize,
    area: Rc<Cell<Area>>,
    dragging: bool,
    /// Where a drag holds the pointer, anywhere in the window: past the text's edge, the text scrolls.
    pointer: Option<gpui::Point<Pixels>>,
    /// When the text last scrolled under a held pointer: the speed is by time, not by frames.
    drifted: Option<Instant>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    typed_at: Option<Instant>,
    size: usize,
}

fn chars(line: &str) -> usize {
    line.chars().count()
}

fn byte(line: &str, at: usize) -> usize {
    line.char_indices().nth(at).map_or(line.len(), |(index, _)| index)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// The brackets of a line that have no pair in it: how many close a block of the lines above,
/// and how many open one. As with the colours, a line is read by itself.
fn balance(line: &str, syntax: Syntax) -> (usize, usize) {
    let (closes, opens) = unmatched(line, syntax);
    (closes.len(), opens.len())
}

/// The same brackets, by their places in the line.
fn unmatched(line: &str, syntax: Syntax) -> (Vec<usize>, Vec<usize>) {
    let (mut closes, mut opens) = (Vec::new(), Vec::new());
    if !matches!(syntax, Syntax::Json | Syntax::Js) {
        return (closes, opens);
    }
    let mut chars = line.chars().enumerate().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '/' if chars.peek().is_some_and(|(_, next)| *next == '/') => break,
            '"' | '\'' | '`' if c == '"' || syntax == Syntax::Js => {
                while let Some((_, inner)) = chars.next() {
                    if inner == '\\' {
                        chars.next();
                    } else if inner == c {
                        break;
                    }
                }
            }
            '{' | '[' => opens.push(at),
            '}' | ']' if !opens.is_empty() => drop(opens.pop()),
            '}' | ']' => closes.push(at),
            _ => {}
        }
    }
    (closes, opens)
}

impl CodeEdit {
    pub fn new(text: &str, syntax: Syntax, focus: FocusHandle) -> Self {
        let list = UniformListScrollHandle::new();
        let bar = Scrollbar::for_handle(list.0.borrow().base_handle.clone());
        let mut edit = CodeEdit {
            lines: Vec::new(),
            folds: Vec::new(),
            caret: (0, 0),
            anchor: (0, 0),
            wanted: None,
            focus,
            syntax,
            read_only: false,
            list,
            bar,
            scroll: 0,
            area: Rc::default(),
            dragging: false,
            pointer: None,
            drifted: None,
            undo: Vec::new(),
            redo: Vec::new(),
            typed_at: None,
            size: 0,
        };
        edit.fill(text);
        edit
    }

    pub fn viewer(text: &str, syntax: Syntax, focus: FocusHandle) -> Self {
        let mut edit = CodeEdit::new(text, syntax, focus);
        edit.read_only = true;
        edit
    }

    fn fill(&mut self, text: &str) {
        self.lines = text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line).to_string()).collect();
        self.size = text.len();
        self.folds.clear();
        self.caret = (0, 0);
        self.anchor = (0, 0);
        self.wanted = None;
        self.scroll = 0;
    }

    /// Replaces the text from outside. The history starts again.
    pub fn set(&mut self, text: &str) {
        self.fill(text);
        self.undo.clear();
        self.redo.clear();
        self.list.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Adds lines at the end and shows them (the console).
    pub fn append(&mut self, text: &str) {
        let follows = self.caret.0 + 1 >= self.lines.len();
        if self.lines.len() == 1 && self.lines[0].is_empty() {
            self.lines.clear();
        }
        self.lines.extend(text.split('\n').map(str::to_string));
        self.size += text.len() + 1;
        // A console that grew past what anyone scrolls back through drops its oldest lines.
        if self.lines.len() > 20_000 {
            let cut = self.lines.len() - 15_000;
            self.lines.drain(..cut);
            self.folds.clear();
            self.caret.0 = self.caret.0.saturating_sub(cut);
            self.anchor.0 = self.anchor.0.saturating_sub(cut);
        }
        if follows && self.caret == self.anchor {
            let last = self.lines.len() - 1;
            self.caret = (last, 0);
            self.anchor = self.caret;
            self.list.scroll_to_item(self.row_of(last), ScrollStrategy::Top);
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn is_blank(&self) -> bool {
        self.lines.iter().all(|line| line.trim().is_empty())
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn caret(&self) -> Pos {
        self.caret
    }

    // Folding

    /// The block that the line opens, as a fold; `None` when it opens none, or nothing closes it.
    fn fold_at(&self, start: usize) -> Option<Fold> {
        let mut depth = balance(self.lines.get(start)?, self.syntax).1;
        if depth == 0 {
            return None;
        }
        for (index, line) in self.lines.iter().enumerate().skip(start + 1) {
            let (closes, opens) = balance(line, self.syntax);
            if closes >= depth {
                // A line that closes the block and opens the next (`} else {`) stays in view.
                let closed = opens == 0 && line.trim_start().starts_with(['}', ']']);
                let last = if closed { index } else { index - 1 };
                return (last > start).then_some(Fold { start, last, closed });
            }
            depth = depth - closes + opens;
        }
        None
    }

    /// Whether the line has a block to fold: by the line alone, it is asked for every row drawn.
    fn opens(&self, line: usize) -> bool {
        line + 1 < self.lines.len() && balance(&self.lines[line], self.syntax).1 > 0
    }

    fn folded(&self, line: usize) -> Option<Fold> {
        self.folds.iter().find(|fold| fold.start == line).copied()
    }

    /// The folds that hide lines by themselves: not those inside another.
    fn outer(&self) -> impl Iterator<Item = &Fold> {
        let mut until = None;
        self.folds.iter().filter(move |fold| {
            if until.is_some_and(|until| fold.start <= until) {
                return false;
            }
            until = Some(fold.last);
            true
        })
    }

    fn hidden(&self, line: usize) -> bool {
        self.outer().any(|fold| fold.start < line && line <= fold.last)
    }

    /// The lines in view: the rows of the list.
    fn rows(&self) -> usize {
        self.lines.len().saturating_sub(self.outer().map(|fold| fold.last - fold.start).sum()).max(1)
    }

    /// The row a line is drawn in; a hidden line's is that of the line it is folded into.
    fn row_of(&self, line: usize) -> usize {
        line - self.outer().take_while(|fold| fold.start < line).map(|fold| fold.last.min(line) - fold.start).sum::<usize>()
    }

    fn line_of(&self, row: usize) -> usize {
        let mut line = row;
        for fold in self.outer() {
            if fold.start >= line {
                break;
            }
            line += fold.last - fold.start;
        }
        line.min(self.lines.len() - 1)
    }

    /// The fold that hides a line.
    fn over(&self, line: usize) -> Option<Fold> {
        self.outer().find(|fold| fold.start < line && line <= fold.last).copied()
    }

    /// What stands for a folded block after its first line: the line that closes it, when one does.
    fn tail(&self, fold: Fold) -> String {
        if fold.closed { format!(" … {}", self.lines[fold.last].trim_start()) } else { " …".to_string() }
    }

    /// A place in the last line of a folded block is a place in its tail, so that a selection
    /// can end past the block, and before the comma after it: where in the tail, in characters.
    fn tail_at(&self, fold: Fold, (row, col): Pos) -> Option<usize> {
        if row != fold.last {
            return None;
        }
        let line = &self.lines[row];
        let indent = chars(line) - chars(line.trim_start());
        if fold.closed { (col >= indent).then(|| 3 + col - indent) } else { (col == chars(line)).then_some(2) }
    }

    /// The place in the text of a place in a tail; `None` for the tail's start, the first line's end.
    fn tail_pos(&self, fold: Fold, offset: usize) -> Option<Pos> {
        let line = &self.lines[fold.last];
        match fold.closed {
            _ if offset < 2 => None,
            true => Some((fold.last, (chars(line) - chars(line.trim_start()) + offset.saturating_sub(3)).min(chars(line)))),
            false => Some((fold.last, chars(line))),
        }
    }

    /// The first place of a fold's tail.
    fn tail_start(&self, fold: Fold) -> Pos {
        self.tail_pos(fold, 3).unwrap_or((fold.last, 0))
    }

    /// A folded block from its bracket to the bracket that closes it.
    fn block(&self, fold: Fold) -> (Pos, Pos) {
        let (_, opens) = unmatched(&self.lines[fold.start], self.syntax);
        let (closes, _) = unmatched(&self.lines[fold.last], self.syntax);
        let from = (fold.start, opens.first().copied().unwrap_or(0));
        let close = closes.get(opens.len().min(closes.len()).saturating_sub(1)).filter(|_| fold.closed);
        (from, close.map_or((fold.last, chars(&self.lines[fold.last])), |at| (fold.last, at + 1)))
    }

    /// Opens every fold that hides the caret; in a fold's tail it is not hidden.
    fn unhide(&mut self) {
        let line = self.caret.0;
        if self.over(line).is_some_and(|fold| self.tail_at(fold, self.caret).is_none()) {
            self.folds.retain(|fold| !(fold.start < line && line <= fold.last));
        }
    }

    /// Folds the block that a line opens, or opens it again.
    pub fn toggle(&mut self, line: usize) {
        if let Some(at) = self.folds.iter().position(|fold| fold.start == line) {
            self.folds.remove(at);
        } else if let Some(fold) = self.fold_at(line) {
            let at = self.folds.partition_point(|other| other.start < line);
            self.folds.insert(at, fold);
            // A caret that was in the block waits at the end of what is left of it.
            let inside = |pos: Pos| fold.start < pos.0 && pos.0 <= fold.last;
            if inside(self.caret) || inside(self.anchor) {
                self.caret = (line, chars(&self.lines[line]));
                self.anchor = self.caret;
            }
        }
    }

    /// The line that opens the block a line is in (the block it closes, for one that closes one).
    fn enclosing(&self, row: usize) -> Option<usize> {
        let mut need = balance(&self.lines[row], self.syntax).0.saturating_sub(1);
        for index in (0..row).rev() {
            let (closes, opens) = balance(&self.lines[index], self.syntax);
            if opens > need {
                return Some(index);
            }
            need = need - opens + closes;
        }
        None
    }

    /// The keys: folds the block the caret is in, or opens the one folded into the caret's line.
    fn fold_here(&mut self, fold: bool) {
        let row = self.caret.0;
        let is_folded = self.folded(row).is_some();
        if !fold && is_folded {
            self.toggle(row);
        } else if fold
            && !is_folded
            && let Some(start) = Some(row).filter(|row| self.opens(*row)).or_else(|| self.enclosing(row))
            && self.folded(start).is_none()
        {
            self.toggle(start);
        }
        self.reveal();
    }

    /// The lines an edit is about to touch, and how many lines there are: for [`Self::refold`].
    fn touched(&self) -> (usize, usize, usize) {
        (self.caret.0.min(self.anchor.0), self.caret.0.max(self.anchor.0), self.lines.len())
    }

    /// After an edit, the folds follow the text: those below it move with their lines, those it
    /// touched are found again from their first lines, and one whose block is gone opens.
    fn refold(&mut self, (top, bottom, count): (usize, usize, usize)) {
        if self.folds.is_empty() {
            return;
        }
        let now = self.lines.len();
        let moved = |line: usize| (line + now).checked_sub(count);
        for fold in std::mem::take(&mut self.folds) {
            let kept = if fold.last + 1 < top {
                Some(fold)
            } else if fold.start > bottom + 1 {
                moved(fold.start).zip(moved(fold.last)).map(|(start, last)| Fold { start, last, ..fold })
            } else if fold.start > top && fold.start <= bottom {
                None
            } else if fold.start > bottom || (fold.start == top && self.caret.0 < top) {
                // The line after the edit, or one joined to the line above it.
                moved(fold.start).and_then(|start| self.fold_at(start))
            } else {
                // The first line may have been pushed down by lines put in before it.
                let pushed = (fold.start == top && now > count).then(|| fold.start + now - count);
                self.fold_at(fold.start).or_else(|| pushed.and_then(|start| self.fold_at(start)))
            };
            self.folds.extend(kept.filter(|fold| fold.last < now));
        }
        self.folds.sort_by_key(|fold| fold.start);
        self.folds.dedup_by_key(|fold| fold.start);
    }

    // The selection

    fn clamp(&self, (row, col): Pos) -> Pos {
        let row = row.min(self.lines.len() - 1);
        (row, col.min(chars(&self.lines[row])))
    }

    fn span(&self) -> Option<(Pos, Pos)> {
        (self.caret != self.anchor).then(|| (self.caret.min(self.anchor), self.caret.max(self.anchor)))
    }

    fn end(&self) -> Pos {
        let last = self.lines.len() - 1;
        (last, chars(&self.lines[last]))
    }

    fn move_to(&mut self, to: Pos, extend: bool) {
        self.caret = self.clamp(to);
        self.unhide();
        if !extend {
            self.anchor = self.caret;
        }
        self.typed_at = None;
        self.reveal();
    }

    pub fn select_all(&mut self) {
        self.anchor = (0, 0);
        self.caret = self.end();
    }

    fn range_text(&self, from: Pos, to: Pos) -> String {
        if from.0 == to.0 {
            let line = &self.lines[from.0];
            return line[byte(line, from.1)..byte(line, to.1)].to_string();
        }
        let mut out = String::new();
        let first = &self.lines[from.0];
        out.push_str(&first[byte(first, from.1)..]);
        for line in &self.lines[from.0 + 1..to.0] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        let last = &self.lines[to.0];
        out.push_str(&last[..byte(last, to.1)]);
        out
    }

    pub fn selected(&self) -> Option<String> {
        self.span().map(|(from, to)| self.range_text(from, to))
    }

    fn delete_range(&mut self, from: Pos, to: Pos) {
        let tail = {
            let last = &self.lines[to.0];
            last[byte(last, to.1)..].to_string()
        };
        let cut = byte(&self.lines[from.0], from.1);
        self.lines[from.0].truncate(cut);
        self.lines[from.0].push_str(&tail);
        self.lines.drain(from.0 + 1..=to.0);
        self.caret = from;
        self.anchor = from;
    }

    fn delete_selected(&mut self) -> bool {
        match self.span() {
            Some((from, to)) => {
                self.delete_range(from, to);
                true
            }
            None => false,
        }
    }

    /// Puts text in at the caret, over what is selected.
    fn put(&mut self, text: &str) {
        self.delete_selected();
        let (row, col) = self.caret;
        let at = byte(&self.lines[row], col);
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if !text.contains('\n') {
            self.lines[row].insert_str(at, &text);
            self.caret = (row, col + chars(&text));
        } else {
            let tail = self.lines[row].split_off(at);
            let mut pieces = text.split('\n');
            self.lines[row].push_str(pieces.next().unwrap_or(""));
            let mut at_row = row;
            for piece in pieces {
                at_row += 1;
                self.lines.insert(at_row, piece.to_string());
            }
            let col = chars(&self.lines[at_row]);
            self.lines[at_row].push_str(&tail);
            self.caret = (at_row, col);
        }
        self.anchor = self.caret;
    }

    /// Replaces what is selected (or adds at the caret) as one undo step.
    pub fn insert(&mut self, text: &str) {
        let was = self.touched();
        self.record(false);
        self.put(text);
        self.refold(was);
        self.unhide();
        self.reveal();
    }

    fn word_end(&self, (row, col): Pos, forward: bool) -> Pos {
        let line: Vec<char> = self.lines[row].chars().collect();
        let mut at = col;
        if forward {
            if at >= line.len() {
                return if row + 1 < self.lines.len() { (row + 1, 0) } else { (row, at) };
            }
            while at < line.len() && !is_word(line[at]) {
                at += 1;
            }
            while at < line.len() && is_word(line[at]) {
                at += 1;
            }
        } else {
            if at == 0 {
                return if row > 0 { (row - 1, chars(&self.lines[row - 1])) } else { (0, 0) };
            }
            while at > 0 && !is_word(line[at - 1]) {
                at -= 1;
            }
            while at > 0 && is_word(line[at - 1]) {
                at -= 1;
            }
        }
        (row, at)
    }

    fn select_word(&mut self, (row, col): Pos) {
        let line: Vec<char> = self.lines[row].chars().collect();
        let col = col.min(line.len());
        let kind = |c: char| if is_word(c) { 0 } else if c.is_whitespace() { 1 } else { 2 };
        let Some(under) = line.get(col).or(line.get(col.wrapping_sub(1))).copied() else { return };
        let (mut lo, mut hi) = (col.min(line.len().saturating_sub(1)), col.min(line.len().saturating_sub(1)));
        while lo > 0 && kind(line[lo - 1]) == kind(under) {
            lo -= 1;
        }
        while hi < line.len() && kind(line[hi]) == kind(under) {
            hi += 1;
        }
        self.anchor = (row, lo);
        self.caret = (row, hi);
    }

    // Undo

    fn record(&mut self, typing: bool) {
        let now = Instant::now();
        let run = typing && self.typed_at.is_some_and(|at| now.duration_since(at) < RUN);
        self.typed_at = typing.then_some(now);
        if run {
            return;
        }
        self.undo.push(Snap { lines: self.lines.clone(), caret: self.caret });
        let keep = if self.size > LARGE { 8 } else { HISTORY };
        if self.undo.len() > keep {
            let over = self.undo.len() - keep;
            self.undo.drain(..over);
        }
        self.redo.clear();
    }

    fn step(&mut self, back: bool) -> bool {
        self.typed_at = None;
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(snap) = from.pop() else { return false };
        to.push(Snap { lines: std::mem::replace(&mut self.lines, snap.lines), caret: self.caret });
        self.folds.clear();
        self.caret = self.clamp(snap.caret);
        self.anchor = self.caret;
        self.reveal();
        true
    }

    // Keys

    fn comment(&mut self) {
        let mark = match self.syntax {
            Syntax::Js | Syntax::Json => "//",
            _ => return,
        };
        self.record(false);
        let rows = self.span().map_or(self.caret.0..=self.caret.0, |(from, to)| from.0..=to.0);
        let out = self.lines[rows.clone()].iter().filter(|line| !line.trim().is_empty()).all(|line| line.trim_start().starts_with(mark));
        for row in rows {
            let line = &mut self.lines[row];
            let indent = line.len() - line.trim_start().len();
            if out {
                if line[indent..].starts_with(mark) {
                    let cut = if line[indent + mark.len()..].starts_with(' ') { mark.len() + 1 } else { mark.len() };
                    line.replace_range(indent..indent + cut, "");
                }
            } else if !line.trim().is_empty() {
                line.insert_str(indent, &format!("{mark} "));
            }
        }
        self.caret = self.clamp(self.caret);
        self.anchor = self.clamp(self.anchor);
    }

    fn indent(&mut self, back: bool) {
        let rows = self.span().map_or(self.caret.0..=self.caret.0, |(from, to)| from.0..=to.0);
        self.record(false);
        for row in rows {
            let line = &mut self.lines[row];
            if back {
                let cut = line.chars().take(2).take_while(|c| *c == ' ').count().max(usize::from(line.starts_with('\t')));
                line.replace_range(..cut, "");
            } else if !line.is_empty() {
                line.insert_str(0, "  ");
            }
        }
        self.caret = self.clamp(self.caret);
        self.anchor = self.clamp(self.anchor);
    }

    fn newline(&mut self) {
        let (row, col) = self.span().map_or(self.caret, |(from, _)| from);
        let line = &self.lines[row];
        let mut indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let before = line.chars().take(col).filter(|c| !c.is_whitespace()).last();
        let after = line.chars().nth(col);
        let opens = matches!(before, Some('{' | '[' | '('));
        if indent.len() > col {
            indent.truncate(col);
        }
        if opens && matches!(after, Some('}' | ']' | ')')) && self.span().is_none() {
            // Between a pair of brackets: the caret gets a line of its own, one step in.
            self.put(&format!("\n{indent}  \n{indent}"));
            self.caret = (row + 1, chars(&indent) + 2);
            self.anchor = self.caret;
        } else {
            self.put(&format!("\n{indent}{}", if opens { "  " } else { "" }));
        }
    }

    /// The rows a page holds, from what was drawn last.
    fn page(&self) -> usize {
        let height: f32 = self.list.0.borrow().base_handle.bounds().size.height.into();
        ((height / LINE) as usize).saturating_sub(1).max(1)
    }

    /// Applies a key press. `clipboard` is what a paste would insert; what a copy or a cut takes
    /// goes to `copied`.
    pub fn press(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        mods: Mods,
        clipboard: Option<String>,
        copied: &mut Option<String>,
    ) -> Did {
        let was = self.touched();
        let did = self.apply(key, key_char, mods, clipboard, copied);
        if did == Did::Edited {
            self.refold(was);
            self.unhide();
            self.reveal();
        }
        did
    }

    fn apply(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        mods: Mods,
        clipboard: Option<String>,
        copied: &mut Option<String>,
    ) -> Did {
        let Mods { command, word, shift } = mods;
        let typed = key_char.is_some_and(|c| !c.is_empty() && !c.chars().any(char::is_control));
        let (row, col) = self.caret;
        let last = self.lines.len() - 1;
        let count = chars(&self.lines[row]);
        // Up, down, and over a line's end go by the lines in view: a folded block is stepped over.
        let (at, rows) = (self.row_of(row), self.rows());
        // The fold whose tail the caret is in, and the one folded into the caret's line.
        let (tail, here) = (self.over(row), self.folded(row).filter(|_| !self.hidden(row)));
        let free = shift || self.span().is_none();

        // Moving
        let to = match (key, tail, here) {
            ("left", Some(fold), _) if command => Some((fold.start, 0)),
            ("home", Some(fold), _) => Some((fold.start, self.lines[fold.start].chars().take_while(|c| c.is_whitespace()).count())),
            ("left", Some(fold), _) if !word && free && (col == 0 || self.tail_at(fold, (row, col - 1)).is_none()) => {
                Some((fold.start, usize::MAX))
            }
            ("right", _, Some(fold)) if command => Some((fold.last, usize::MAX)),
            ("end", _, Some(fold)) => Some((fold.last, usize::MAX)),
            ("right", _, Some(fold)) if free && col >= count => Some(self.tail_start(fold)),
            _ => None,
        };
        let mut vertical = false;
        let to = to.or_else(|| match key {
            "left" if command => Some((row, 0)),
            "right" if command => Some((row, count)),
            "up" if command => Some((0, 0)),
            "down" if command => Some(self.end()),
            "left" if word => Some(self.word_end(self.caret, false)),
            "right" if word => Some(self.word_end(self.caret, true)),
            "left" | "right" if !shift && self.span().is_some() => {
                let (from, to) = self.span().expect("a selection");
                Some(if key == "left" { from } else { to })
            }
            // Onto the line above, after what is folded into it.
            "left" if col == 0 => Some(if at > 0 {
                let above = self.line_of(at - 1);
                (self.folded(above).map_or(above, |fold| fold.last), usize::MAX)
            } else {
                (0, 0)
            }),
            "left" => Some((row, col - 1)),
            "right" if col >= count => Some(if at + 1 < rows { (self.line_of(at + 1), 0) } else { (row, count) }),
            "right" => Some((row, col + 1)),
            "home" => {
                // To the first character of the line's text, then to the line's start.
                let indent = self.lines[row].chars().take_while(|c| c.is_whitespace()).count();
                Some((row, if col == indent { 0 } else { indent }))
            }
            "end" => Some((row, count)),
            "up" | "down" | "pageup" | "pagedown" => {
                let wanted = self.wanted.unwrap_or(col);
                let step = if key.starts_with("page") { self.page() } else { 1 };
                let target = if key.ends_with("up") {
                    if at == 0 { Some((0, 0)) } else { Some((self.line_of(at.saturating_sub(step)), wanted)) }
                } else if at + 1 >= rows {
                    Some((row, count))
                } else {
                    Some((self.line_of((at + step).min(rows - 1)), wanted))
                };
                if let Some(to) = target {
                    self.move_to(to, shift);
                    self.wanted = Some(wanted);
                }
                vertical = true;
                None
            }
            _ => None,
        });
        if vertical {
            return Did::Moved;
        }
        if let Some(mut to) = to {
            // In a tail, a step back that would go into the hidden lines goes before the tail.
            if let Some(fold) = tail.filter(|fold| fold.start < to.0 && to.0 <= fold.last)
                && self.tail_at(fold, self.clamp(to)).is_none()
            {
                to = (fold.start, usize::MAX);
            }
            self.move_to(to, shift);
            self.wanted = None;
            return Did::Moved;
        }
        self.wanted = None;

        match key {
            "escape" => return Did::Escape,
            "a" if command => {
                self.select_all();
                return Did::Moved;
            }
            "c" if command => {
                *copied = self.selected();
                return Did::Moved;
            }
            // Send, save: the window's shortcuts.
            "enter" if command => return Did::Pass,
            "[" | "]" if command && word => {
                self.fold_here(key == "[");
                return Did::Moved;
            }
            _ if self.read_only => return if command || key == "tab" { Did::Pass } else { Did::Moved },
            "x" if command => {
                *copied = self.selected();
                if copied.is_some() {
                    self.record(false);
                    self.delete_selected();
                }
            }
            "v" if command => {
                if let Some(text) = clipboard {
                    self.record(false);
                    self.put(&text);
                }
            }
            "z" if command && shift => drop(self.step(false)),
            "z" if command => drop(self.step(true)),
            "y" if command => drop(self.step(false)),
            "/" if command => self.comment(),
            "]" if command => self.indent(false),
            "[" if command => self.indent(true),
            _ if command => return Did::Pass,
            "enter" => {
                self.record(false);
                self.newline();
            }
            "tab" if shift => self.indent(true),
            "tab" if self.span().is_some_and(|(from, to)| from.0 != to.0) => self.indent(false),
            "tab" => {
                self.record(false);
                self.put("  ");
            }
            "backspace" | "delete" => {
                self.record(self.span().is_none() && !word);
                if !self.delete_selected() {
                    let (from, to) = match (key, word) {
                        ("backspace", true) => (self.word_end(self.caret, false), self.caret),
                        ("backspace", false) if col == 0 && row == 0 => return Did::Moved,
                        ("backspace", false) if col == 0 => ((row - 1, chars(&self.lines[row - 1])), self.caret),
                        ("backspace", false) => {
                            // A step of indentation goes at once.
                            let line = &self.lines[row];
                            let lead = line.chars().take(col).all(|c| c == ' ');
                            ((row, if lead && col >= 2 && col % 2 == 0 { col - 2 } else { col - 1 }), self.caret)
                        }
                        (_, true) => (self.caret, self.word_end(self.caret, true)),
                        (_, false) if col >= count && row == last => return Did::Moved,
                        (_, false) if col >= count => (self.caret, (row + 1, 0)),
                        (_, false) => (self.caret, (row, col + 1)),
                    };
                    self.delete_range(from, to);
                }
            }
            "space" => {
                self.record(self.span().is_none());
                self.put(" ");
            }
            _ if typed => {
                let text = key_char.unwrap_or_default();
                self.record(self.span().is_none());
                // A closing bracket typed where the line is only indentation steps back out.
                if matches!(text, "}" | "]") && self.span().is_none() {
                    let line = &mut self.lines[row];
                    if col >= 2 && line.chars().take(col).all(|c| c == ' ') && chars(line) == col {
                        line.truncate(col - 2);
                        self.caret = (row, col - 2);
                        self.anchor = self.caret;
                    }
                }
                self.put(text);
            }
            _ => return Did::Pass,
        }
        self.reveal();
        Did::Edited
    }

    /// Applies a key press with the app's clipboard.
    pub fn key(&mut self, event: &KeyDownEvent, cx: &mut App) -> Did {
        let k = &event.keystroke;
        let mods = Mods {
            command: if cfg!(target_os = "macos") { k.modifiers.platform } else { k.modifiers.control },
            word: if cfg!(target_os = "macos") { k.modifiers.alt || k.modifiers.control } else { k.modifiers.alt },
            shift: k.modifiers.shift,
        };
        // Only a paste reads the clipboard: it can hold megabytes.
        let clipboard = (mods.command && k.key == "v").then(|| cx.read_from_clipboard().and_then(|c| c.text())).flatten();
        let mut copied = None;
        let did = self.press(&k.key, k.key_char.as_deref(), mods, clipboard, &mut copied);
        if let Some(text) = copied.filter(|text: &String| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if did == Did::Edited {
            self.size = self.lines.iter().map(|line| line.len() + 1).sum();
        }
        did
    }

    // The view

    /// How many characters of a line fit the width the text was drawn in.
    fn columns(&self) -> usize {
        let width: f32 = self.area.get().width.into();
        ((width / ADVANCE) as usize).max(8)
    }

    /// Scrolls so that the caret is in view.
    fn reveal(&mut self) {
        let (row, mut col) = self.caret;
        if let Some(fold) = self.over(row) {
            col = chars(&self.lines[fold.start]) + self.tail_at(fold, self.caret).unwrap_or(0);
        }
        self.list.scroll_to_item(self.row_of(row), ScrollStrategy::Top);
        let columns = self.columns();
        if col < self.scroll {
            self.scroll = col.saturating_sub(4);
        } else if col + 2 > self.scroll + columns {
            self.scroll = col + 2 - columns;
        }
    }

    /// The place in the text under a point of the window.
    fn at(&self, position: gpui::Point<Pixels>, window: &Window) -> Pos {
        let handle = self.list.0.borrow().base_handle.clone();
        let top = handle.bounds().origin.y + handle.offset().y;
        let row = (f32::from(position.y - top) / LINE).floor().max(0.) as usize;
        let row = self.line_of(row.min(self.rows() - 1));
        let mut shown: String = self.lines[row].chars().skip(self.scroll).take(self.columns() + 2).map(display).collect();
        let text = shown.len();
        let fold = self.folded(row).filter(|_| self.scroll + self.columns() + 2 >= chars(&self.lines[row]));
        if let Some(fold) = fold {
            shown.extend(self.tail(fold).chars().map(display));
        }
        let run = TextRun {
            len: shown.len(),
            font: font(),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(shown.clone().into(), px(SIZE), &[run], None);
        let index = shaped.closest_index_for_x(position.x - self.area.get().left).min(shown.len());
        if let Some(fold) = fold.filter(|_| index > text) {
            return self.tail_pos(fold, shown[text..index].chars().count()).unwrap_or((row, chars(&self.lines[row])));
        }
        (row, self.scroll + shown[..index].chars().count())
    }

    pub fn mouse_down(&mut self, event: &MouseDownEvent, window: &Window) {
        let at = self.at(event.position, window);
        match event.click_count {
            1 => {
                self.move_to(at, event.modifiers.shift);
                self.dragging = true;
            }
            // On a folded block (its bracket, its tail): the block, as it would be copied.
            2 => match self.over(at.0).or(self.folded(at.0).filter(|_| at.1 >= chars(&self.lines[at.0]))) {
                Some(fold) => (self.anchor, self.caret) = self.block(fold),
                None => self.select_word(at),
            },
            _ => {
                // The line, with what is folded into it.
                let at = (self.line_of(self.row_of(at.0)), 0);
                self.anchor = at;
                let next = self.row_of(at.0) + 1;
                self.caret = if next < self.rows() { (self.line_of(next), 0) } else { self.end() };
            }
        }
        self.wanted = None;
    }

    /// The mouse moved, anywhere in the window; `true` when the selection changed.
    pub fn mouse_move(&mut self, event: &MouseMoveEvent, window: &Window) -> bool {
        if !event.dragging() {
            self.release();
            return false;
        }
        if !self.dragging {
            return false;
        }
        self.pointer = Some(event.position);
        let (position, _) = self.held(event.position);
        let at = self.clamp(self.at(position, window));
        let changed = at != self.caret;
        self.caret = at;
        changed
    }

    /// The button is up: the drag is over.
    pub fn release(&mut self) {
        self.dragging = false;
        self.pointer = None;
        self.drifted = None;
    }

    /// A pointer brought back onto the lines in view, and how far above (less than 0) or below them it was.
    fn held(&self, position: gpui::Point<Pixels>) -> (gpui::Point<Pixels>, f32) {
        let bounds = self.list.0.borrow().base_handle.bounds();
        let (top, bottom) = (bounds.top(), bounds.bottom());
        if position.y < top {
            (point(position.x, top), f32::from(position.y - top))
        } else if position.y >= bottom {
            (point(position.x, bottom - px(1.)), f32::from(position.y - bottom) + 1.)
        } else {
            (position, 0.)
        }
    }

    /// While a drag holds the pointer above or below the text, the text scrolls under it, the faster
    /// the farther the pointer is, and the selection grows with it. `true` while it scrolls.
    fn drift(&mut self, window: &Window) -> bool {
        let Some(pointer) = self.pointer.filter(|_| self.dragging) else { return false };
        let (edge, over) = self.held(pointer);
        if over == 0. {
            self.drifted = None;
            return false;
        }
        let now = Instant::now();
        let passed = self.drifted.replace(now).map_or(0.016, |then| now.duration_since(then).as_secs_f32().min(0.05));
        let speed = (over.abs() * 15.).clamp(150., 3000.);
        let handle = self.list.0.borrow().base_handle.clone();
        let (offset, limit) = (handle.offset(), f32::from(handle.max_offset().y).max(0.));
        let y = (f32::from(offset.y) - speed * passed * over.signum()).clamp(-limit, 0.);
        let moved = y != f32::from(offset.y);
        if moved {
            handle.set_offset(point(offset.x, px(y)));
        } else {
            self.drifted = None;
        }
        self.caret = self.clamp(self.at(edge, window));
        moved
    }

    /// A sideways turn of the wheel; `true` when the text moved.
    pub fn wheel(&mut self, event: &ScrollEvent) -> bool {
        let delta = event.delta.pixel_delta(px(LINE));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        let dx = if event.modifiers.shift && dx == 0. { dy } else { dx };
        if dx.abs() <= dy.abs() && !event.modifiers.shift || dx == 0. {
            return false;
        }
        let longest = self.longest();
        let limit = longest.saturating_sub(self.columns().saturating_sub(4));
        let step = ((dx.abs() / ADVANCE).ceil() as usize).max(1);
        let next = if dx < 0. { (self.scroll + step).min(limit) } else { self.scroll.saturating_sub(step) };
        let changed = next != self.scroll;
        self.scroll = next;
        changed
    }

    /// The longest of the lines in view, in characters.
    fn longest(&self) -> usize {
        let handle = self.list.0.borrow().base_handle.clone();
        let first = (f32::from(-handle.offset().y) / LINE).max(0.) as usize;
        let count = (f32::from(handle.bounds().size.height) / LINE) as usize + 2;
        (first..(first + count).min(self.rows())).map(|row| chars(&self.lines[self.line_of(row)])).max().unwrap_or(0)
    }
}

/// The keys held with a key: Cmd (Ctrl off macOS), the one that moves by words, Shift.
#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub command: bool,
    pub word: bool,
    pub shift: bool,
}

fn font() -> Font {
    gpui::font(theme::MONO)
}

/// A character as it is drawn: a tab takes one place, so that places in the text and on the
/// screen stay the same.
fn display(c: char) -> char {
    if c == '\t' || c.is_control() { ' ' } else { c }
}

// Colours

#[derive(Clone, Copy, PartialEq)]
enum Paint {
    Text,
    Muted,
    Key,
    String,
    Number,
    Word,
    Comment,
    Variable,
}

fn colour(paint: Paint, t: &Theme) -> Hsla {
    match paint {
        Paint::Text => t.text,
        Paint::Muted => t.muted,
        Paint::Key => t.accent,
        Paint::String => t.success,
        Paint::Number => t.warning,
        Paint::Word => gpui::rgb(if t.dark { 0xb477cf } else { 0xa449ab }).into(),
        Paint::Comment => t.placeholder,
        Paint::Variable => gpui::rgb(if t.dark { 0xdfc184 } else { 0xad6e25 }).into(),
    }
}

const KEYWORDS: &[&str] = &[
    "const", "let", "var", "function", "return", "if", "else", "for", "while", "do", "break", "continue", "new", "typeof",
    "instanceof", "in", "of", "try", "catch", "finally", "throw", "async", "await", "class", "extends", "switch", "case",
    "default", "delete", "void", "this", "true", "false", "null", "undefined",
];

/// A colour for every character of a line. A line is coloured by itself: a comment or a string
/// that runs over lines is not known to be one on its later lines.
fn paints(line: &[char], syntax: Syntax) -> Vec<Paint> {
    let mut out = vec![Paint::Text; line.len()];
    let mut at = 0;
    match syntax {
        Syntax::Plain => {}
        Syntax::Http => {
            if let Some(colon) = line.iter().position(|c| *c == ':') {
                out[..colon].fill(Paint::Key);
                out[colon] = Paint::Muted;
            }
        }
        Syntax::Json | Syntax::Js => {
            while at < line.len() {
                let c = line[at];
                if c == '/' && line.get(at + 1) == Some(&'/') {
                    out[at..].fill(Paint::Comment);
                    break;
                } else if c == '"' || (syntax == Syntax::Js && (c == '\'' || c == '`')) {
                    let mut end = at + 1;
                    while end < line.len() && line[end] != c {
                        end += if line[end] == '\\' { 2 } else { 1 };
                    }
                    let end = (end + 1).min(line.len());
                    // A string before a colon is a key.
                    let key = syntax == Syntax::Json && line[end..].iter().find(|c| !c.is_whitespace()) == Some(&':');
                    out[at..end].fill(if key { Paint::Key } else { Paint::String });
                    at = end;
                    continue;
                } else if c.is_ascii_digit() || (c == '-' && line.get(at + 1).is_some_and(char::is_ascii_digit)) {
                    let before = at.checked_sub(1).map(|i| line[i]);
                    if before.is_none_or(|b| !is_word(b)) {
                        let mut end = at + 1;
                        while end < line.len() && (line[end].is_ascii_alphanumeric() || matches!(line[end], '.' | '+' | '-') && matches!(line[end - 1], 'e' | 'E' | '0'..='9')) {
                            end += 1;
                        }
                        out[at..end].fill(Paint::Number);
                        at = end;
                        continue;
                    }
                } else if is_word(c) {
                    let mut end = at;
                    while end < line.len() && is_word(line[end]) {
                        end += 1;
                    }
                    let word: String = line[at..end].iter().collect();
                    if KEYWORDS.contains(&word.as_str()) && at.checked_sub(1).is_none_or(|i| line[i] != '.') {
                        out[at..end].fill(Paint::Word);
                    } else if syntax == Syntax::Js && line.get(end) == Some(&'(') {
                        out[at..end].fill(Paint::Key);
                    }
                    at = end;
                    continue;
                } else if matches!(c, '{' | '}' | '[' | ']' | ',' | ':' | ';' | '(' | ')') {
                    out[at] = Paint::Muted;
                }
                at += 1;
            }
        }
    }
    // Variables, wherever they are.
    let mut at = 0;
    while at + 3 < line.len() {
        if line[at] == '{' && line[at + 1] == '{' {
            if let Some(close) = (at + 2..line.len() - 1).find(|i| line[*i] == '}' && line[*i + 1] == '}') {
                out[at..close + 2].fill(Paint::Variable);
                at = close + 2;
                continue;
            }
        }
        at += 1;
    }
    out
}

// Drawing

/// How an editor is drawn.
#[derive(Clone, Default)]
pub struct Look {
    pub placeholder: SharedString,
    pub numbers: bool,
    /// After a key that changed the text.
    pub on_edit: Option<Run>,
}

/// What a row needs to paint itself.
struct Row {
    shown: String,
    paints: Vec<Paint>,
    /// The selected part of what is shown, in characters, and whether it runs on to the next line.
    selected: Option<(usize, usize, bool)>,
    caret: Option<usize>,
    /// What stands for the block folded into the line, after its text.
    tail: Option<String>,
}

impl CodeEdit {
    fn row(&self, index: usize, focused: bool, columns: usize) -> Row {
        let line: Vec<char> = self.lines[index].chars().collect();
        let all = paints(&line, self.syntax);
        let from = self.scroll.min(line.len());
        let to = (self.scroll + columns + 2).min(line.len());
        let fold = self.folded(index).filter(|_| to == line.len());
        let tail = fold.map(|fold| self.tail(fold).chars().map(display).collect::<String>());
        let width = to - from + tail.as_deref().map_or(0, chars);
        // Where a place is on this row: in the line, or in the tail of what is folded into it.
        let place = |pos: Pos| match pos.0 == index {
            true => Some(pos.1.clamp(from, to) - from),
            false => fold.and_then(|fold| self.tail_at(fold, pos)).map(|offset| to - from + offset),
        };
        // The last of the lines this row stands for.
        let last = self.folded(index).map_or(index, |fold| fold.last);
        let selected = self.span().filter(|(lo, hi)| lo.0 <= last && index <= hi.0).and_then(|(lo, hi)| {
            let start = if lo.0 < index { 0 } else { place(lo)? };
            let end = if hi.0 > last { width } else { place(hi)? };
            Some((start, end, hi.0 > last))
        });
        let caret = match self.caret.0 == index {
            _ if !focused => None,
            true => (self.caret.1 >= from && self.caret.1 <= to).then(|| self.caret.1 - from),
            false => place(self.caret),
        };
        Row { shown: line[from..to].iter().copied().map(display).collect(), paints: all[from..to].to_vec(), selected, caret, tail }
    }
}

fn paint_row(row: Row, t: Theme, placeholder: Option<SharedString>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let (text, paints): (SharedString, Vec<Paint>) = match placeholder {
        Some(placeholder) => {
            let count = placeholder.chars().count();
            (placeholder, vec![Paint::Comment; count])
        }
        None => {
            let (mut text, mut paints) = (row.shown.clone(), row.paints);
            if let Some(tail) = &row.tail {
                text.push_str(tail);
                paints.resize(paints.len() + chars(tail), Paint::Muted);
            }
            (text.into(), paints)
        }
    };
    // Runs of one colour, measured in bytes.
    let mut runs: Vec<TextRun> = Vec::new();
    let mut last: Option<Paint> = None;
    for (c, paint) in text.chars().zip(&paints) {
        match runs.last_mut().filter(|_| last == Some(*paint)) {
            Some(run) => run.len += c.len_utf8(),
            None => runs.push(TextRun {
                len: c.len_utf8(),
                font: font(),
                color: colour(*paint, &t),
                background_color: None,
                underline: None,
                strikethrough: None,
            }),
        }
        last = Some(*paint);
    }
    let shaped = window.text_system().shape_line(text.clone(), px(SIZE), &runs, None);
    let x = |column: usize| shaped.x_for_index(byte(&text, column));
    let top = bounds.origin.y;
    if let Some((from, to, on)) = row.selected {
        let end = x(to) + if on { px(ADVANCE) } else { px(0.) };
        if end > x(from) {
            window.paint_quad(fill(
                Bounds::new(point(bounds.origin.x + x(from), top), size(end - x(from), px(LINE))),
                t.selection,
            ));
        }
    }
    let _ = shaped.paint(point(bounds.origin.x, top + px((LINE - SIZE * 1.3) / 2.)), px(SIZE * 1.3), TextAlign::Left, None, window, cx);
    if let Some(column) = row.caret {
        window.paint_quad(fill(Bounds::new(point(bounds.origin.x + x(column), top + px(2.)), size(px(1.5), px(LINE - 4.))), t.accent));
    }
}

/// Draws an editor that `get` finds in the workspace, filling the box it is put in.
pub fn view(
    id: impl Into<SharedString>,
    get: impl Fn(&mut Workspace) -> Option<&mut CodeEdit> + Clone + 'static,
    look: Look,
    window: &mut Window,
    cx: &mut Context<Workspace>,
    workspace: &mut Workspace,
) -> Stateful<Div> {
    let t = workspace.theme;
    let id: SharedString = id.into();
    let Some(edit) = get(workspace) else { return div().id("code-none") };
    if edit.drift(window) {
        cx.on_next_frame(window, |_, _, cx| cx.notify());
    }
    let dragging = edit.dragging;
    let focused = edit.focus.is_focused(window);
    let (handle, list, bar) = (edit.focus.clone(), edit.list.clone(), edit.bar.clone());
    let (count, rows, read_only) = (edit.lines.len(), edit.rows(), edit.read_only);
    let blank = count == 1 && edit.lines[0].is_empty();
    let caret_row = (focused && !read_only && edit.span().is_none()).then(|| edit.line_of(edit.row_of(edit.caret.0)));
    let area = edit.area.clone();
    let gutter = if look.numbers { GUTTER.max(14. + 7.3 * count.to_string().len() as f32) } else { 10. };

    let rows = uniform_list(gpui::ElementId::Name(format!("code-{id}").into()), rows, {
        let get = get.clone();
        let placeholder = look.placeholder.clone();
        cx.processor(move |this: &mut Workspace, range: std::ops::Range<usize>, window, cx| {
            let Some(edit) = get(this) else { return Vec::new() };
            let focused = edit.focus.is_focused(window);
            let columns = edit.columns();
            let rows = edit.rows();
            range
                .filter(|at| *at < rows)
                .map(|at| {
                    let index = edit.line_of(at);
                    let row = edit.row(index, focused, columns);
                    let folded = edit.folded(index).is_some();
                    let mark = look.numbers && (folded || edit.opens(index));
                    let get = get.clone();
                    let area = area.clone();
                    let hint = (blank && index == 0 && !placeholder.is_empty()).then(|| placeholder.clone());
                    div()
                        .flex()
                        .h(px(LINE))
                        .w_full()
                        .when(caret_row == Some(index), |d| d.bg(t.element_hover.opacity(0.4)))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_end()
                                .w(px(gutter))
                                .when(!look.numbers, |d| d.pr(px(10.)))
                                .text_size(px(theme::TINY))
                                .font_family(theme::MONO)
                                .text_color(if caret_row == Some(index) { t.muted } else { t.placeholder.opacity(0.7) })
                                .when(look.numbers, |d| {
                                    d.child((index + 1).to_string()).child(
                                        div().flex().flex_none().items_center().justify_center().w(px(MARK)).h_full().when(mark, |d| {
                                            let (name, color) = if folded { ("chevron-right", t.text) } else { ("chevron-down", t.placeholder) };
                                            d.cursor_pointer().child(ui::icon(name, 11., color)).on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                                    if let Some(edit) = get(this) {
                                                        edit.toggle(index);
                                                    }
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                        }),
                                    )
                                }),
                        )
                        .child(
                            canvas(
                                move |bounds, window, _| {
                                    // The rows of this frame were cut to the width of the frame before:
                                    // when that was another width (none yet, on the first one), draw again.
                                    if area.get().width != bounds.size.width {
                                        window.request_animation_frame();
                                    }
                                    area.set(Area { left: bounds.origin.x, width: bounds.size.width })
                                },
                                move |bounds, _, window, cx| paint_row(row, t, hint, bounds, window, cx),
                            )
                            .flex_1()
                            .h_full(),
                        )
                })
                .collect()
        })
    })
    .track_scroll(&list)
    .size_full();

    div()
        .id(gpui::ElementId::Name(format!("code-box-{id}").into()))
        .track_focus(&handle)
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .cursor_text()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener({
                let get = get.clone();
                move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(edit) = get(this) {
                        edit.mouse_down(event, window);
                        window.focus(&edit.focus, cx);
                        cx.notify();
                    }
                }
            }),
        )
        // A drag is followed over the whole window: past the text's edge it scrolls the text.
        .when(dragging, |d| {
            let (workspace, get) = (cx.weak_entity(), get.clone());
            d.child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event({
                            let (workspace, get) = (workspace.clone(), get.clone());
                            move |event: &MouseMoveEvent, phase, window, cx| {
                                if phase == DispatchPhase::Capture {
                                    let _ = workspace.update(cx, |this, cx| {
                                        if let Some(edit) = get(this) {
                                            edit.mouse_move(event, window);
                                            cx.notify();
                                        }
                                    });
                                }
                            }
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let _ = workspace.update(cx, |this, cx| {
                                    if let Some(edit) = get(this) {
                                        edit.release();
                                        cx.notify();
                                    }
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
        })
        .on_scroll(cx.listener({
            let get = get.clone();
            move |this, event: &ScrollEvent, _, cx| {
                if get(this).is_some_and(|edit| edit.wheel(event)) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            let Some(edit) = get(this) else { return };
            match edit.key(event, cx) {
                Did::Pass => return,
                Did::Escape => window.focus(&this.focus, cx),
                Did::Moved => {}
                Did::Edited => {
                    if let Some(on_edit) = &look.on_edit {
                        on_edit(this, window, cx);
                    }
                }
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .child(rows)
        .child(bar.bar(&t))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The editing, without a window: the state is all that is tested, and a focus handle needs an app.
    struct Edit(CodeEdit);

    fn edit(cx: &mut gpui::TestAppContext, text: &str) -> Edit {
        Edit(cx.update(|cx| CodeEdit::new(text, Syntax::Js, cx.focus_handle())))
    }

    impl Edit {
        fn press(&mut self, key: &str, mods: &str) -> Option<String> {
            let mods = Mods { command: mods.contains('c'), word: mods.contains('w'), shift: mods.contains('s') };
            let typed = (key.chars().count() == 1 && !mods.command).then_some(key);
            let mut copied = None;
            self.0.press(key, typed, mods, Some("P\nQ".into()), &mut copied);
            copied
        }

        fn type_in(&mut self, text: &str) {
            for c in text.chars() {
                match c {
                    '\n' => self.press("enter", ""),
                    ' ' => self.press("space", ""),
                    c => self.press(&c.to_string(), ""),
                };
            }
        }
    }

    #[gpui::test]
    fn typing_splits_joins_and_indents(cx: &mut gpui::TestAppContext) {
        let mut e = edit(cx, "");
        e.type_in("if (a) {\nb;\n}");
        assert_eq!(e.0.text(), "if (a) {\n  b;\n}");
        e.press("up", "");
        e.press("home", "");
        e.press("backspace", "");
        assert_eq!(e.0.text(), "if (a) {\nb;\n}");
        e.press("backspace", "");
        assert_eq!((e.0.text().as_str(), e.0.caret()), ("if (a) {b;\n}", (0, 8)));
        e.press("delete", "");
        e.press("end", "");
        e.press("delete", "");
        assert_eq!(e.0.text(), "if (a) {;}");
        // Enter between brackets opens a line for the caret.
        let mut e = edit(cx, "{}");
        e.press("right", "");
        e.press("enter", "");
        e.type_in("x");
        assert_eq!(e.0.text(), "{\n  x\n}");
    }

    #[gpui::test]
    fn a_selection_over_lines_is_copied_cut_replaced_and_undone(cx: &mut gpui::TestAppContext) {
        let mut e = edit(cx, "one\ntwo\nthree");
        e.press("right", "");
        e.press("down", "s");
        e.press("down", "s");
        e.press("right", "s");
        assert_eq!(e.press("c", "c").as_deref(), Some("ne\ntwo\nth"));
        assert_eq!(e.press("x", "c").as_deref(), Some("ne\ntwo\nth"));
        assert_eq!(e.0.text(), "oree");
        e.press("z", "c");
        assert_eq!(e.0.text(), "one\ntwo\nthree");
        e.press("a", "c");
        e.press("v", "c");
        assert_eq!((e.0.text().as_str(), e.0.caret()), ("P\nQ", (1, 1)));
        e.press("z", "c");
        e.press("z", "cs");
        assert_eq!(e.0.text(), "P\nQ");
    }

    #[gpui::test]
    fn the_caret_moves_by_words_lines_and_keeps_its_column(cx: &mut gpui::TestAppContext) {
        let mut e = edit(cx, "pm.request.headers\n\nlong line here");
        e.press("right", "w");
        assert_eq!(e.0.caret(), (0, 2));
        e.press("right", "c");
        assert_eq!(e.0.caret(), (0, 18));
        e.press("down", "");
        e.press("down", "");
        assert_eq!(e.0.caret(), (2, 14));
        e.press("left", "w");
        e.press("backspace", "w");
        assert_eq!(e.0.text(), "pm.request.headers\n\nlong here");
        e.press("up", "c");
        assert_eq!(e.0.caret(), (0, 0));
        e.press("left", "");
        e.press("down", "c");
        assert_eq!(e.0.caret(), (2, 9));
    }

    #[gpui::test]
    fn lines_are_commented_and_indented_together(cx: &mut gpui::TestAppContext) {
        let mut e = edit(cx, "a();\n  b();\n\nc();");
        e.press("a", "c");
        e.press("/", "c");
        assert_eq!(e.0.text(), "// a();\n  // b();\n\n// c();");
        e.press("/", "c");
        assert_eq!(e.0.text(), "a();\n  b();\n\nc();");
        e.press("tab", "");
        assert_eq!(e.0.text(), "  a();\n    b();\n\n  c();");
        e.press("tab", "s");
        e.press("tab", "s");
        assert_eq!(e.0.text(), "a();\nb();\n\nc();");
    }

    #[gpui::test]
    fn a_block_folds_is_stepped_over_and_follows_the_text(cx: &mut gpui::TestAppContext) {
        let mut e = edit(cx, "{\n  \"a\": {\n    \"b\": [\n      1 // ]\n    ]\n  },\n  \"c\": \"}\"\n}");
        assert!(e.0.opens(0) && e.0.opens(1) && e.0.opens(2) && !e.0.opens(3) && !e.0.opens(6));
        e.0.toggle(2);
        e.0.toggle(1);
        assert_eq!(e.0.folded(1), Some(Fold { start: 1, last: 5, closed: true }));
        assert_eq!((e.0.rows(), e.0.line_of(2), e.0.row_of(6), e.0.row_of(4)), (4, 6, 2, 1));
        assert_eq!(e.0.row(1, false, 80).tail.as_deref(), Some(" … },"));
        // The caret goes around the block, by lines and by characters.
        e.press("down", "");
        e.press("down", "");
        assert_eq!(e.0.caret(), (6, 0));
        e.press("left", "");
        assert_eq!(e.0.caret(), (5, 4));
        e.press("right", "");
        assert_eq!(e.0.caret(), (6, 0));
        // The tail is the block's last line: a selection ends in it, and the block is copied whole.
        for _ in 0..4 {
            e.press("left", "");
        }
        assert_eq!(e.0.caret(), (1, 8));
        e.press("left", "");
        e.press("end", "s");
        assert_eq!(e.0.caret(), (5, 4));
        assert_eq!(e.press("c", "c").as_deref(), Some("{\n    \"b\": [\n      1 // ]\n    ]\n  },"));
        // (No window: the text is taken to be 8 characters wide, and has scrolled sideways.)
        e.0.scroll = 0;
        assert_eq!(e.0.row(1, true, 80).selected, Some((7, 13, false)));
        assert_eq!(e.0.row(1, true, 80).caret, Some(13));
        e.press("left", "s");
        e.press("left", "s");
        e.0.scroll = 0;
        assert_eq!((e.0.caret(), e.0.row(1, true, 80).selected), ((5, 2), Some((7, 11, false))));
        e.press("left", "s");
        assert_eq!((e.0.caret(), e.0.rows()), ((1, 8), 4));
        e.press("right", "");
        e.press("right", "");
        assert_eq!((e.0.caret(), e.0.rows()), ((5, 2), 4));
        e.press("home", "");
        assert_eq!(e.0.caret(), (1, 2));
        assert_eq!(e.0.block(e.0.folded(1).unwrap()), ((1, 7), (5, 3)));
        e.0.move_to((6, 0), false);
        // Text typed below leaves the fold; lines put in above move it.
        e.type_in("x");
        e.press("up", "c");
        e.press("enter", "");
        assert_eq!((e.0.folded(2).map(|fold| fold.last), e.0.rows()), (Some(6), 5));
        e.press("backspace", "");
        assert_eq!(e.0.folded(1).map(|fold| fold.last), Some(5));
        // A fold opens by its line; the one inside it is as it was. The keys fold from inside.
        e.0.toggle(1);
        assert_eq!((e.0.rows(), e.0.folded(2).map(|fold| fold.last)), (6, Some(4)));
        e.0.toggle(2);
        e.0.move_to((3, 2), false);
        e.press("[", "cw");
        assert_eq!((e.0.folded(2).is_some(), e.0.caret()), (true, (2, 10)));
        e.press("]", "cw");
        assert_eq!(e.0.rows(), 8);
        // A block whose bracket is deleted is a block no more.
        e.0.toggle(1);
        e.0.move_to((1, 8), false);
        e.press("backspace", "");
        assert_eq!((e.0.folded(1), e.0.rows()), (None, 8));
        // `} else {` closes one block and opens the next: it stays in view.
        let mut e = edit(cx, "if (a) {\n  b;\n} else {\n  c;\n}");
        e.0.toggle(0);
        assert_eq!((e.0.folded(0), e.0.rows()), (Some(Fold { start: 0, last: 1, closed: false }), 4));
        e.0.toggle(2);
        assert_eq!(e.0.rows(), 2);
    }

    #[gpui::test]
    fn a_viewer_selects_and_copies_but_does_not_change(cx: &mut gpui::TestAppContext) {
        let mut e = edit(cx, "{\"a\": 1}");
        e.0.read_only = true;
        e.type_in("x\n");
        e.press("backspace", "");
        e.press("v", "c");
        assert_eq!(e.0.text(), "{\"a\": 1}");
        e.press("a", "c");
        assert_eq!(e.press("c", "c").as_deref(), Some("{\"a\": 1}"));
        e.0.append("more\nlines");
        assert_eq!(e.0.line_count(), 3);
    }

    #[test]
    fn json_keys_strings_numbers_and_variables_are_coloured() {
        let line: Vec<char> = r#"  "name": "{{who}} x", "n": -1.5e3, "ok": true // note"#.chars().collect();
        let got = paints(&line, Syntax::Json);
        let at = |needle: &str| {
            let text: String = line.iter().collect();
            text[..text.find(needle).unwrap()].chars().count()
        };
        assert!(got[at("name")] == Paint::Key);
        assert!(got[at("{{who}}")] == Paint::Variable && got[at(" x\"")] == Paint::String);
        assert!(got[at("-1.5e3")] == Paint::Number && got[at("e3")] == Paint::Number);
        assert!(got[at("true")] == Paint::Word);
        assert!(got[at("// note")] == Paint::Comment);
        let line: Vec<char> = "pm.test('a', function () { return 1 })".chars().collect();
        let got = paints(&line, Syntax::Js);
        assert!(got[3] == Paint::Key && got[8] == Paint::String && got[13] == Paint::Word);
    }
}
