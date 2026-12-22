//! The one-line text field every input shares: the state (text, caret, selection, undo), the
//! keyboard (`handle`) and what it draws (`content`). Taken from the Horizon launcher
//! (`launcher/src/line_edit.rs`). Positions count characters, not bytes.
//!
//! A cell of a table is such a field that opens: without the focus it draws the start of its text
//! on one line (`closed`), with it all of its text, wrapped, over what is below (`opened`).

// Shared with gcp-log-explorer as it is, or kept whole: not every part is used here.
#![allow(dead_code)]

use crate::theme::Theme;
use gpui::{
    App, Bounds, Context, Div, Font, HighlightStyle, Hsla, InteractiveElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ShapedLine, SharedString, StyledText, TextAlign, TextRun, Window, black, canvas, div, fill,
    point, prelude::*, px,
};
use std::{cell::RefCell, rc::Rc};

/// What a key did to the field.
#[derive(Debug, PartialEq)]
pub(crate) enum Key {
    Enter,
    Escape,
    /// Not the field's: Tab (focus), shortcuts.
    Pass,
    /// The caret or the selection moved; the text is the same.
    Moved,
    /// The text changed.
    Edited,
    /// Ctrl/Cmd-V: `handle` inserts the clipboard's first line.
    Paste,
    /// Ctrl/Cmd-C: `handle` puts this on the clipboard.
    Copy(String),
    /// Ctrl/Cmd-X: the text changed; `handle` puts this on the clipboard.
    Cut(String),
}

/// What the last edit was, so a run of typing undoes as one step.
#[derive(Clone, Copy, PartialEq)]
enum Run {
    None,
    Typing,
    Deleting,
    Other,
}

/// Where the text was drawn last frame, and how: what turns a mouse position into a character.
struct Area {
    bounds: Bounds<Pixels>,
    font: Font,
    size: Pixels,
    mask: bool,
    marks: bool,
}

/// A line's height in a field that is open, and the most lines it shows before it scrolls.
pub(crate) const LINE: f32 = 20.;
const LINES: usize = 12;
/// The characters a closed field draws: more than any box is wide.
const CLOSED: usize = 400;
/// How far a space at the end of a line may stand past the width: the field's padding.
const HANG: f32 = 7.5;

/// How an open field is drawn. The font is given, not read from the box: the lines are counted
/// before the box is laid out.
#[derive(Clone, PartialEq)]
pub(crate) struct Open {
    pub font: Font,
    pub size: Pixels,
    /// The width the text wraps at.
    pub width: Pixels,
    /// What is not seen is drawn: a space as a dot, a tab as an arrow, a line end as ↵.
    pub marks: bool,
}

/// The lines an open field is drawn as, each from a character to before another, kept while the
/// text and the look are the same.
struct Wrap {
    text: String,
    look: Open,
    lines: Vec<(usize, usize)>,
}

struct Snap {
    text: String,
    caret: usize,
}

pub(crate) struct LineEdit {
    text: String,
    caret: usize,
    /// The other end of the selection; equal to `caret` when nothing is selected.
    anchor: usize,
    scroll: usize,
    max: usize,
    /// How many characters the box shows.
    visible: usize,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    run: Run,
    area: Rc<RefCell<Option<Area>>>,
    /// A drag that started in this field is on.
    dragging: bool,
    /// Takes line ends and tabs: Shift-Enter, a paste of several lines.
    multiline: bool,
    /// What the field is drawn as while it is open, and the first of its lines that shows.
    wrap: Option<Wrap>,
    top: usize,
    /// Where the caret was when the open field was drawn last: it scrolls to a caret that moved.
    revealed: Option<usize>,
    /// What is left of a turn of the wheel that was less than a line.
    drift: f32,
    /// Where the caret keeps to while it moves up and down over shorter lines.
    wanted: Option<Pixels>,
}

impl Default for LineEdit {
    fn default() -> Self {
        LineEdit::new(String::new(), 256, 60)
    }
}

const HISTORY: usize = 100;

impl LineEdit {
    pub(crate) fn new(text: String, max: usize, visible: usize) -> Self {
        let caret = text.chars().count();
        let mut e = LineEdit {
            text,
            caret,
            anchor: caret,
            scroll: 0,
            max,
            visible,
            undo: Vec::new(),
            redo: Vec::new(),
            run: Run::None,
            area: Rc::default(),
            dragging: false,
            multiline: false,
            wrap: None,
            top: 0,
            revealed: None,
            drift: 0.,
            wanted: None,
        };
        e.reveal();
        e
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text from outside (not an edit: no undo), the caret at its end.
    pub(crate) fn set(&mut self, text: String) {
        let multiline = self.multiline;
        *self = LineEdit::new(text, self.max, self.visible);
        self.multiline = multiline;
    }

    /// Whether the field takes line ends and tabs.
    pub(crate) fn lines(&mut self, on: bool) {
        self.multiline = on;
    }

    /// How many characters the box shows.
    pub(crate) fn show(&mut self, visible: usize) {
        self.visible = visible;
        self.reveal();
    }

    /// Where the caret is, in characters.
    pub(crate) fn caret(&self) -> usize {
        self.caret
    }

    /// How many characters the text has.
    pub(crate) fn count(&self) -> usize {
        self.len()
    }

    /// Puts the caret at `at` and drops the selection.
    pub(crate) fn place(&mut self, at: usize) {
        self.move_to(at, false);
        self.reveal();
    }

    pub(crate) fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    /// The end of the selection the caret is not at.
    pub(crate) fn anchor(&self) -> usize {
        self.anchor
    }

    /// Selects from `anchor` to `caret`, where the caret then is.
    pub(crate) fn select(&mut self, anchor: usize, caret: usize) {
        self.move_to(caret, false);
        self.anchor = anchor.min(self.len());
        self.reveal();
    }

    pub(crate) fn deselect(&mut self) {
        self.anchor = self.caret;
    }

    pub(crate) fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.len();
    }

    /// The character under `pos`, from where the text was drawn last frame.
    pub(crate) fn index_at(&self, window: &Window, pos: Point<Pixels>) -> Option<usize> {
        let area = self.area.borrow();
        let a = area.as_ref()?;
        if let Some(wrap) = self.wrap() {
            let row = (f32::from(pos.y - a.bounds.origin.y) / LINE).floor().max(0.) as usize + self.top;
            return Some(wrap.index_at(&self.text, row.min(wrap.lines.len() - 1), pos.x - a.bounds.origin.x, window));
        }
        let shown: String = self
            .text
            .chars()
            .skip(self.scroll)
            .take(self.visible)
            .map(|c| if a.mask { '•' } else { drawn(c, a.marks).0 })
            .collect();
        let line = shape(&shown, &a.font, a.size, window);
        let at = line
            .closest_index_for_x(pos.x - a.bounds.origin.x)
            .min(shown.len());
        Some(self.scroll + shown[..at].chars().count())
    }

    /// The lines of the open field, when they are those of the text as it is now.
    fn wrap(&self) -> Option<&Wrap> {
        self.wrap.as_ref().filter(|wrap| wrap.text == self.text)
    }

    /// The ends of the line the caret is on in the open field: where Home and End take it.
    fn row(&self) -> Option<(usize, usize)> {
        let wrap = self.wrap()?;
        Some(wrap.ends(wrap.row_of(self.caret)))
    }

    /// Moves the caret a line up or down in the open field, keeping its place over shorter lines;
    /// from the first line to the start of the text and from the last to its end. `false` when
    /// the field is not open.
    pub(crate) fn line_move(&mut self, down: bool, extend: bool, window: &Window) -> bool {
        let Some(wrap) = self.wrap() else { return false };
        let row = wrap.row_of(self.caret);
        let x = self.wanted.unwrap_or_else(|| wrap.x_of(&self.text, row, self.caret, window));
        let to = match (down, row) {
            (true, row) if row + 1 < wrap.lines.len() => wrap.index_at(&self.text, row + 1, x, window),
            (true, _) => self.len(),
            (false, 0) => 0,
            (false, row) => wrap.index_at(&self.text, row - 1, x, window),
        };
        self.move_to(to, extend);
        self.wanted = Some(x);
        true
    }

    /// A turn of the wheel over the open field, in pixels; `true` when its lines moved.
    pub(crate) fn wheel(&mut self, dy: f32) -> bool {
        let Some(count) = self.wrap.as_ref().map(|wrap| wrap.lines.len()) else { return false };
        self.drift -= dy;
        let steps = (self.drift / LINE).trunc();
        self.drift -= steps * LINE;
        let top = (self.top as f32 + steps).clamp(0., count.saturating_sub(LINES) as f32) as usize;
        let moved = top != self.top;
        self.top = top;
        moved
    }

    pub(crate) fn select_word(&mut self, at: usize) {
        self.anchor = self.word(at, false);
        self.caret = self.word(at, true).max(self.anchor);
        self.run = Run::None;
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte(&self, at: usize) -> usize {
        self.text
            .char_indices()
            .nth(at)
            .map_or(self.text.len(), |(i, _)| i)
    }

    fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn selected(&self) -> String {
        let (lo, hi) = self.range();
        self.text.chars().skip(lo).take(hi - lo).collect()
    }

    fn snap(&self) -> Snap {
        Snap {
            text: self.text.clone(),
            caret: self.caret,
        }
    }

    /// Runs an edit and remembers the text it replaced for undo, unless it changed nothing
    /// (typing a "t" over a selected "t") or continues a run. A run of typing is one step per
    /// word: `split` starts a new one.
    fn edit(&mut self, run: Run, split: bool, f: impl FnOnce(&mut Self)) {
        let prev = self.snap();
        let prev_run = self.run;
        f(self);
        if self.text == prev.text {
            self.run = prev_run;
            return;
        }
        if run == Run::Other || run != prev_run || split {
            if self.undo.len() == HISTORY {
                self.undo.remove(0);
            }
            self.undo.push(prev);
        }
        self.redo.clear();
        self.run = run;
    }

    fn restore(&mut self, s: Snap) {
        self.text = s.text;
        self.caret = s.caret;
        self.anchor = s.caret;
        self.run = Run::None;
    }

    fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snap());
            self.restore(s);
        }
    }

    fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snap());
            self.restore(s);
        }
    }

    fn delete_selection(&mut self) -> bool {
        let (lo, hi) = self.range();
        if lo == hi {
            return false;
        }
        self.text.replace_range(self.byte(lo)..self.byte(hi), "");
        self.caret = lo;
        self.anchor = lo;
        true
    }

    fn put(&mut self, s: &str) {
        self.delete_selection();
        let room = self.max.saturating_sub(self.len());
        let lines = self.multiline;
        let s: String = s.chars().filter(|c| !c.is_control() || lines && matches!(c, '\n' | '\t')).take(room).collect();
        self.text.insert_str(self.byte(self.caret), &s);
        self.caret += s.chars().count();
        self.anchor = self.caret;
    }

    /// Replaces the selection with `s` (control characters dropped; a field of several lines
    /// keeps line ends and tabs), up to the length limit.
    pub(crate) fn insert(&mut self, s: &str) {
        self.edit(Run::Other, false, |e| e.put(s));
        self.reveal();
    }

    fn move_to(&mut self, at: usize, extend: bool) {
        self.caret = at.min(self.len());
        if !extend {
            self.anchor = self.caret;
        }
        self.run = Run::None;
        self.wanted = None;
    }

    /// The start of the word before `from`, or the end of the one after it.
    fn word(&self, from: usize, forward: bool) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = from;
        if forward {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            while i < chars.len() && !chars[i].is_whitespace() {
                i += 1;
            }
        } else {
            while i > 0 && chars[i - 1].is_whitespace() {
                i -= 1;
            }
            while i > 0 && !chars[i - 1].is_whitespace() {
                i -= 1;
            }
        }
        i
    }

    /// Applies a key press. `command` is Ctrl, or Cmd on macOS.
    pub(crate) fn key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        command: bool,
        shift: bool,
    ) -> Key {
        let (lo, hi) = self.range();
        self.wanted = None;
        let out = match key {
            "enter" if shift && self.multiline => {
                self.edit(Run::Other, false, |e| e.put("\n"));
                Key::Edited
            }
            "enter" => Key::Enter,
            "escape" => Key::Escape,
            "left" if !shift && lo != hi && !command => {
                self.move_to(lo, false);
                Key::Moved
            }
            "right" if !shift && lo != hi && !command => {
                self.move_to(hi, false);
                Key::Moved
            }
            "left" => {
                let to = if command {
                    self.word(self.caret, false)
                } else {
                    self.caret.saturating_sub(1)
                };
                self.move_to(to, shift);
                Key::Moved
            }
            "right" => {
                let to = if command {
                    self.word(self.caret, true)
                } else {
                    self.caret + 1
                };
                self.move_to(to, shift);
                Key::Moved
            }
            "home" => {
                let to = self.row().map_or(0, |(start, _)| start);
                self.move_to(to, shift);
                Key::Moved
            }
            "end" => {
                let to = self.row().map_or(self.len(), |(_, end)| end);
                self.move_to(to, shift);
                Key::Moved
            }
            "backspace" | "delete" => {
                let run = if lo == hi { Run::Deleting } else { Run::Other };
                self.edit(run, false, |e| {
                    if !e.delete_selection() {
                        let (from, to) = match (key, command) {
                            ("backspace", false) => (e.caret.saturating_sub(1), e.caret),
                            ("backspace", true) => (e.word(e.caret, false), e.caret),
                            (_, false) => (e.caret, (e.caret + 1).min(e.len())),
                            (_, true) => (e.caret, e.word(e.caret, true)),
                        };
                        e.anchor = from;
                        e.caret = to;
                        e.delete_selection();
                    }
                });
                Key::Edited
            }
            "a" if command => {
                self.select_all();
                self.run = Run::None;
                Key::Moved
            }
            "z" if command && shift => {
                self.redo();
                Key::Edited
            }
            "z" if command => {
                self.undo();
                Key::Edited
            }
            "y" if command => {
                self.redo();
                Key::Edited
            }
            "c" if command => Key::Copy(self.selected()),
            "x" if command => {
                let cut = self.selected();
                self.edit(Run::Other, false, |e| {
                    e.delete_selection();
                });
                Key::Cut(cut)
            }
            "v" if command => Key::Paste,
            _ if command => Key::Pass,
            // Not every platform gives Space a character.
            "space" => {
                let run = if lo == hi { Run::Typing } else { Run::Other };
                self.edit(run, false, |e| e.put(" "));
                Key::Edited
            }
            _ => match key_char {
                Some(ch) if !ch.is_empty() && !ch.chars().any(char::is_control) => {
                    let starts_word = !ch.starts_with(char::is_whitespace)
                        && self
                            .text
                            .chars()
                            .nth(self.caret.wrapping_sub(1))
                            .is_some_and(char::is_whitespace);
                    let run = if lo == hi { Run::Typing } else { Run::Other };
                    self.edit(run, starts_word, |e| e.put(ch));
                    Key::Edited
                }
                _ => Key::Pass,
            },
        };
        self.reveal();
        out
    }

    /// Scrolls the field so the caret shows.
    fn reveal(&mut self) {
        if self.caret < self.scroll {
            self.scroll = self.caret;
        } else if self.caret > self.scroll + self.visible {
            self.scroll = self.caret - self.visible;
        }
    }

    /// What shows: the text before the selection, the selection, the text after, and whether the
    /// caret sits before the selection (otherwise after it). `whole` shows all of it selected.
    fn view(&self, whole: bool) -> (String, String, String, bool) {
        let (lo, hi) = if whole { (0, self.len()) } else { self.range() };
        let end = self.scroll + self.visible;
        let part = |a: usize, b: usize| -> String {
            let (a, b) = (a.max(self.scroll), b.min(end));
            self.text
                .chars()
                .skip(a)
                .take(b.saturating_sub(a))
                .collect()
        };
        (
            part(0, lo),
            part(lo, hi),
            part(hi, usize::MAX),
            self.caret == lo,
        )
    }
}

/// What a paste puts in a one-line field.
fn pasted(clipboard: &str) -> String {
    // A pasted id or JSON often ends with a newline, and JSON spans lines: the lines are joined.
    clipboard.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// What a paste puts in a field of several lines: the text as it is, without the line end that a
/// copied line brings.
fn pasted_lines(clipboard: &str) -> String {
    clipboard.replace("\r\n", "\n").replace('\r', "\n").trim_end_matches('\n').to_string()
}

/// A character as a field draws it, and whether that is a mark for one that is not seen. With
/// `marks` a space is a dot, a tab an arrow and a line end ↵, as an editor that renders whitespace
/// shows them; without, they are spaces. Either way a character takes one place, so that places
/// in the text and on the screen are the same, and a line end never breaks the row.
fn drawn(c: char, marks: bool) -> (char, bool) {
    if !marks {
        return (if c.is_control() { ' ' } else { c }, false);
    }
    match c {
        ' ' => ('·', true),
        '\t' => ('→', true),
        '\n' => ('↵', true),
        // The pictures Unicode has for the control characters.
        '\0'..='\x1f' => (char::from_u32(0x2400 + c as u32).unwrap_or('␦'), true),
        '\x7f' => ('␡', true),
        // A no-break space, a zero-width one, a byte order mark: what looks like a space or like nothing.
        c if c.is_control() || c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}') => ('␣', true),
        c => (c, false),
    }
}

/// The byte a character of `s` starts at.
fn offset(s: &str, at: usize) -> usize {
    s.char_indices().nth(at).map_or(s.len(), |(i, _)| i)
}

fn shape(text: &str, font: &Font, size: Pixels, window: &Window) -> ShapedLine {
    let run = TextRun { len: text.len(), font: font.clone(), color: black(), background_color: None, underline: None, strikethrough: None };
    let runs = if text.is_empty() { &[][..] } else { std::slice::from_ref(&run) };
    window.text_system().shape_line(text.to_string().into(), size, runs, None)
}

/// Where a paragraph breaks so that no line is wider than `width`: after the last space that
/// fits, or inside a word that is longer than a line. `edges` are the sides of its characters, one
/// more than there are characters.
fn breaks(chars: &[char], edges: &[f32], width: f32) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut from, mut space) = (0, None);
    for (i, c) in chars.iter().enumerate() {
        let blank = c.is_whitespace();
        // A space or a line end that ends a line stands in the field's padding, not on a line of its own.
        let room = width + if blank { HANG } else { 0. };
        if edges[i + 1] - edges[from] > room && i > from {
            let cut = space.filter(|at| *at > from).unwrap_or(i);
            out.push((from, cut));
            from = cut;
            space = None;
        }
        if blank {
            space = Some(i + 1);
        }
    }
    out.push((from, chars.len()));
    out
}

impl Wrap {
    fn new(text: &str, look: &Open, window: &Window) -> Self {
        let mut lines = Vec::new();
        let mut start = 0;
        let mut parts = text.split('\n').peekable();
        while let Some(part) = parts.next() {
            let mut chars: Vec<char> = part.chars().collect();
            // The line end belongs to the line it ends: it is drawn there, and the caret stands before it.
            if parts.peek().is_some() {
                chars.push('\n');
            }
            let shown: String = chars.iter().map(|c| drawn(*c, look.marks).0).collect();
            let line = shape(&shown, &look.font, look.size, window);
            // The left side of every character, from the glyphs: asking the line for each is quadratic.
            let mut glyphs = line.runs.iter().flat_map(|run| run.glyphs.iter()).peekable();
            let mut edges: Vec<f32> = Vec::with_capacity(chars.len() + 1);
            for (byte, _) in shown.char_indices() {
                while glyphs.next_if(|glyph| glyph.index < byte).is_some() {}
                edges.push(glyphs.peek().map_or(line.width, |glyph| glyph.position.x).into());
            }
            edges.push(line.width.into());
            lines.extend(breaks(&chars, &edges, look.width.into()).into_iter().map(|(from, to)| (start + from, start + to)));
            start += chars.len();
        }
        Wrap { text: text.to_string(), look: look.clone(), lines }
    }

    /// The line a place in the text is drawn on. The end of a line that runs on is the start of
    /// the next.
    fn row_of(&self, at: usize) -> usize {
        self.lines.partition_point(|line| line.0 <= at).saturating_sub(1)
    }

    /// The first and the last place of a line. The last is before the space or the line end that
    /// ends it: after that the caret is on the next line.
    fn ends(&self, row: usize) -> (usize, usize) {
        let (start, end) = self.lines[row];
        (start, if row + 1 < self.lines.len() && end > start { end - 1 } else { end })
    }

    fn shaped(&self, text: &str, row: usize, window: &Window) -> (String, ShapedLine) {
        let (start, end) = self.lines[row];
        let shown: String = text.chars().skip(start).take(end - start).map(|c| drawn(c, self.look.marks).0).collect();
        let line = shape(&shown, &self.look.font, self.look.size, window);
        (shown, line)
    }

    /// How far from the left of its line a place in the text is.
    fn x_of(&self, text: &str, row: usize, at: usize, window: &Window) -> Pixels {
        let (shown, line) = self.shaped(text, row, window);
        line.x_for_index(offset(&shown, at.saturating_sub(self.lines[row].0)))
    }

    /// The place in a line that is nearest to `x`.
    fn index_at(&self, text: &str, row: usize, x: Pixels, window: &Window) -> usize {
        let (shown, line) = self.shaped(text, row, window);
        let at = line.closest_index_for_x(x).min(shown.len());
        (self.lines[row].0 + shown[..at].chars().count()).min(self.ends(row).1)
    }
}

/// The keyboard in a field: moves the caret, edits, copies and pastes. Never returns Paste, Copy
/// or Cut (they are done); Enter, Escape and Pass are the page's.
pub(crate) fn handle(edit: &mut LineEdit, ev: &KeyDownEvent, cx: &mut App) -> Key {
    let k = &ev.keystroke;
    let command = k.modifiers.control || k.modifiers.platform;
    match edit.key(&k.key, k.key_char.as_deref(), command, k.modifiers.shift) {
        Key::Paste => {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                edit.insert(&if edit.multiline { pasted_lines(&text) } else { pasted(&text) });
            }
            Key::Edited
        }
        Key::Copy(s) => {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(s));
            Key::Moved
        }
        Key::Cut(s) => {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(s));
            Key::Edited
        }
        other => other,
    }
}

/// Puts mouse handling on a field's box: a click puts the caret in (Shift extends the selection),
/// a drag selects, a double click selects a word and a triple click the line.
pub(crate) fn mouse<T: 'static, E: InteractiveElement>(
    el: E,
    cx: &mut Context<T>,
    edit: impl Fn(&mut T) -> &mut LineEdit + Clone + 'static,
) -> E {
    let get = edit.clone();
    el.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
            let e = get(this);
            if let Some(at) = e.index_at(window, ev.position) {
                match ev.click_count {
                    1 => e.move_to(at, ev.modifiers.shift),
                    2 => e.select_word(at),
                    _ => e.select_all(),
                }
                e.dragging = true;
                cx.notify();
            }
        }),
    )
    .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
        let e = edit(this);
        if !ev.dragging() {
            e.dragging = false;
        } else if e.dragging {
            if let Some(at) = e.index_at(window, ev.position) {
                e.move_to(at, true);
                cx.notify();
            }
        }
    }))
}

/// What a field draws inside its box: the placeholder while empty, else the text with its
/// selection and caret. `mask` shows dots.
pub(crate) fn content(edit: &LineEdit, t: &Theme, focused: bool, mask: bool, placeholder: SharedString) -> Div {
    let caret = || div().flex_none().w(px(1.5)).h(px(15.)).bg(t.accent);
    if edit.text.is_empty() {
        return div()
            .flex()
            .items_center()
            .when(focused, |d| d.child(caret()))
            .child(div().text_color(t.placeholder).whitespace_nowrap().child(placeholder));
    }
    let (before, selected, after, caret_first) = edit.view(false);
    let text = |s: String| {
        // A line end or a tab that came with the text is a space here: it would break the row.
        let s: String = s.chars().map(|c| if mask { '•' } else { drawn(c, false).0 }).collect();
        div().flex_none().whitespace_nowrap().child(s)
    };
    let area = edit.area.clone();
    div()
        .relative()
        .flex()
        .items_center()
        .text_color(t.text)
        .child(text(before))
        .when(focused && caret_first, |d| d.child(caret()))
        .when(!selected.is_empty(), |d| d.child(text(selected).bg(t.selection)))
        .when(focused && !caret_first, |d| d.child(caret()))
        .child(text(after))
        .child(
            // Records where the text sits and in what font, for the mouse.
            canvas(
                move |bounds, window, _| {
                    let style = window.text_style();
                    *area.borrow_mut() = Some(Area {
                        bounds,
                        font: style.font(),
                        size: style.font_size.to_pixels(window.rem_size()),
                        mask,
                        marks: false,
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
}

/// The colour of a mark for a character that is not seen: faint, and opaque, because a colour
/// that is not would be mixed with the text's where the text is styled.
fn mark_colour(t: &Theme) -> Hsla {
    t.editor.blend(t.placeholder.opacity(0.55))
}

/// What a field that opens draws while it does not have the focus: its text from the start, on
/// one line, cut with … where the box ends.
pub(crate) fn closed(edit: &mut LineEdit, t: &Theme, marks: bool, placeholder: SharedString) -> Div {
    edit.wrap = None;
    edit.revealed = None;
    edit.scroll = 0;
    edit.top = 0;
    if edit.text.is_empty() {
        return div().truncate().text_color(t.placeholder).child(placeholder);
    }
    let mut shown = String::new();
    let mut dim = Vec::new();
    for c in edit.text.chars().take(CLOSED) {
        let (c, mark) = drawn(c, marks);
        if mark {
            dim.push((shown.len()..shown.len() + c.len_utf8(), HighlightStyle { color: Some(mark_colour(t)), ..Default::default() }));
        }
        shown.push(c);
    }
    let area = edit.area.clone();
    div().relative().truncate().text_color(t.text).child(StyledText::new(shown).with_highlights(dim)).child(
        // Records where the text sits and in what font, for the press that opens the field.
        canvas(
            move |bounds, window, _| {
                let style = window.text_style();
                *area.borrow_mut() =
                    Some(Area { bounds, font: style.font(), size: style.font_size.to_pixels(window.rem_size()), mask: false, marks });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full(),
    )
}

/// A line of an open field, ready to paint: the selected part and the caret are bytes of `text`.
struct Piece {
    text: String,
    runs: Vec<TextRun>,
    selected: Option<(usize, usize)>,
    caret: Option<usize>,
}

/// What a field that opens draws while it has the focus: all of its text, wrapped at the look's
/// width, at most `LINES` lines of it at a time. The box it is put in is as high as the lines are.
pub(crate) fn opened(edit: &mut LineEdit, t: &Theme, look: Open, placeholder: SharedString, window: &Window) -> impl IntoElement + use<> {
    if !edit.wrap.as_ref().is_some_and(|wrap| wrap.look == look && wrap.text == edit.text) {
        edit.wrap = Some(Wrap::new(&edit.text, &look, window));
    }
    let wrap = edit.wrap.as_ref().expect("the lines were just made");
    let (count, row) = (wrap.lines.len(), wrap.row_of(edit.caret));
    let rows = count.min(LINES);
    let mut top = edit.top.min(count - rows);
    // A caret that moved is scrolled to; a turn of the wheel leaves it where it is.
    if edit.revealed != Some(edit.caret) {
        top = top.clamp((row + 1).saturating_sub(rows), row);
    }
    let (lo, hi) = edit.range();
    let (first, last) = (wrap.lines[top].0, wrap.lines[top + rows - 1].1);
    let visible: Vec<char> = edit.text.chars().skip(first).take(last - first).collect();
    let run = |len: usize, colour: Hsla| TextRun { len, font: look.font.clone(), color: colour, background_color: None, underline: None, strikethrough: None };
    let mut pieces = Vec::with_capacity(rows);
    for (index, &(start, end)) in wrap.lines[top..top + rows].iter().enumerate() {
        let mut piece = Piece { text: String::new(), runs: Vec::new(), selected: None, caret: None };
        // Where every character starts in what is drawn, and where the last one ends.
        let mut bytes = Vec::with_capacity(end - start + 1);
        let mut was = None;
        for c in &visible[start - first..end - first] {
            let (c, mark) = drawn(*c, look.marks);
            bytes.push(piece.text.len());
            piece.text.push(c);
            match piece.runs.last_mut().filter(|_| was == Some(mark)) {
                Some(run) => run.len += c.len_utf8(),
                None => piece.runs.push(run(c.len_utf8(), if mark { mark_colour(t) } else { t.text })),
            }
            was = Some(mark);
        }
        bytes.push(piece.text.len());
        let (from, to) = (lo.clamp(start, end), hi.clamp(start, end));
        piece.selected = (to > from).then(|| (bytes[from - start], bytes[to - start]));
        piece.caret = (top + index == row).then(|| bytes[edit.caret.clamp(start, end) - start]);
        if edit.text.is_empty() && !placeholder.is_empty() {
            piece.text = placeholder.to_string();
            piece.runs = vec![run(placeholder.len(), t.placeholder)];
        }
        pieces.push(piece);
    }
    edit.top = top;
    edit.revealed = Some(edit.caret);
    let (area, font, size, marks) = (edit.area.clone(), look.font.clone(), look.size, look.marks);
    let (selection, accent, thumb) = (t.selection, t.accent, t.muted.opacity(0.35));
    canvas(
        move |bounds, _, _| *area.borrow_mut() = Some(Area { bounds, font, size, mask: false, marks }),
        move |bounds, _, window, cx| {
            let (left, height) = (bounds.origin.x, size * 1.3);
            for (index, piece) in pieces.iter().enumerate() {
                let y = bounds.origin.y + px(LINE * index as f32);
                let line = window.text_system().shape_line(piece.text.clone().into(), size, &piece.runs, None);
                if let Some((from, to)) = piece.selected {
                    let (from, to) = (line.x_for_index(from), line.x_for_index(to));
                    window.paint_quad(fill(Bounds::new(point(left + from, y), gpui::size(to - from, px(LINE))), selection));
                }
                let _ = line.paint(point(left, y + (px(LINE) - height) / 2.), height, TextAlign::Left, None, window, cx);
                if let Some(at) = piece.caret {
                    window.paint_quad(fill(Bounds::new(point(left + line.x_for_index(at), y + px(2.5)), gpui::size(px(1.5), px(LINE - 5.))), accent));
                }
            }
            // More lines than show: where the ones that show are among them.
            if count > rows {
                let (all, part) = (bounds.size.height, rows as f32 / count as f32);
                let from = all * (top as f32 / count as f32);
                let at = point(bounds.origin.x + bounds.size.width + px(2.), bounds.origin.y + from);
                window.paint_quad(fill(Bounds::new(at, gpui::size(px(3.), all * part)), thumb).corner_radii(px(1.5)));
            }
        },
    )
    .w_full()
    .h(px(LINE * rows as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text: &str) -> LineEdit {
        LineEdit::new(text.into(), 1024, 38)
    }

    fn typed(e: &mut LineEdit, s: &str) {
        for c in s.chars() {
            let key = if c == ' ' { "space" } else { "x" };
            let ch = c.to_string();
            e.key(key, (c != ' ').then_some(ch.as_str()), false, false);
        }
    }

    #[test]
    fn spaces_type_and_the_caret_moves_and_edits_in_the_middle() {
        let mut e = edit("");
        typed(&mut e, "--name Steve");
        assert_eq!(e.text(), "--name Steve");
        for _ in 0..5 {
            e.key("left", None, false, false);
        }
        typed(&mut e, "X");
        assert_eq!(e.text(), "--name XSteve");
        e.key("backspace", None, false, false);
        e.key("delete", None, false, false);
        assert_eq!(e.text(), "--name teve");
        e.key("home", None, false, false);
        e.key("delete", None, false, false);
        assert_eq!(e.text(), "-name teve");
    }

    #[test]
    fn undo_steps_back_a_run_at_a_time_and_redo_returns() {
        let mut e = edit("");
        typed(&mut e, "--name Steve");
        e.key("home", None, false, false);
        e.key("delete", None, false, false);
        e.key("delete", None, false, false);
        assert_eq!(e.text(), "name Steve");
        e.key("z", None, true, false);
        assert_eq!(e.text(), "--name Steve");
        // Typing undoes a word at a time.
        e.key("z", None, true, false);
        assert_eq!(e.text(), "--name ");
        e.key("z", None, true, false);
        assert_eq!(e.text(), "");
        e.key("z", None, true, false);
        assert_eq!(e.text(), "");
        e.key("y", None, true, false);
        assert_eq!(e.text(), "--name ");
        e.key("y", None, true, false);
        assert_eq!(e.text(), "--name Steve");
        e.key("z", None, true, false);
        e.key("z", None, true, true);
        assert_eq!(e.text(), "--name Steve");
        // A paste is a step of its own, and typing after an undo drops the redo.
        e.key("end", None, false, false);
        e.insert("!");
        e.key("z", None, true, false);
        assert_eq!(e.text(), "--name Steve");
        typed(&mut e, "?");
        e.key("y", None, true, false);
        assert_eq!(e.text(), "--name Steve?");
    }

    #[test]
    fn selection_is_replaced_copied_and_cut() {
        let mut e = edit("--name Steve");
        e.key("a", None, true, false);
        assert_eq!(
            e.key("c", None, true, false),
            Key::Copy("--name Steve".into())
        );
        e.key("home", None, false, false);
        for _ in 0..2 {
            e.key("right", None, false, true);
        }
        assert_eq!(e.key("x", None, true, false), Key::Cut("--".into()));
        assert_eq!(e.text(), "name Steve");
        e.key("a", None, true, false);
        e.key("y", Some("y"), false, false);
        assert_eq!(e.text(), "y");
        e.insert("a\nb c");
        assert_eq!(e.text(), "yab c");
        assert_eq!(pasted("{\n  \"a\": 1\n}\n"), "{ \"a\": 1 }");
    }

    #[test]
    fn words_and_the_length_limit() {
        let mut e = edit("one two three");
        e.key("backspace", None, true, false);
        assert_eq!(e.text(), "one two ");
        e.key("left", None, true, false);
        e.key("delete", None, true, false);
        assert_eq!(e.text(), "one  ");
        let mut e = LineEdit::new("abc".into(), 4, 38);
        e.insert("defg");
        assert_eq!(e.text(), "abcd");
        assert_eq!(e.key("tab", None, false, false), Key::Pass);
        assert_eq!(e.key("q", None, true, false), Key::Pass);
        assert_eq!(e.key("enter", Some("\n"), false, false), Key::Enter);
        assert_eq!(e.key("escape", None, false, false), Key::Escape);
    }

    #[test]
    fn an_edit_that_changes_nothing_is_not_an_undo_step() {
        let mut e = edit("test");
        e.key("left", None, false, false);
        e.key("end", None, false, false);
        e.key("left", None, false, true);
        e.key("t", Some("t"), false, false);
        assert_eq!(e.text(), "test");
        e.key("delete", None, false, false);
        e.key("home", None, false, false);
        e.key("backspace", None, false, false);
        e.key("z", None, true, false);
        assert_eq!(e.text(), "test");
        e.insert("");
        e.key("x", Some("x"), false, false);
        assert_eq!(e.text(), "xtest");
        e.key("z", None, true, false);
        assert_eq!(e.text(), "test");
    }

    #[test]
    fn set_resets_the_history_and_a_selected_suggestion_is_replaced() {
        let mut e = edit("My server");
        e.select_all();
        e.key("f", Some("F"), false, false);
        assert_eq!(e.text(), "F");
        e.set("Other".into());
        e.key("z", None, true, false);
        assert_eq!(e.text(), "Other");
    }

    #[test]
    fn a_field_of_several_lines_takes_line_ends_and_a_one_line_field_drops_them() {
        let mut e = edit("ab");
        e.insert("c\td\ne");
        assert_eq!(e.text(), "abcde");
        assert_eq!(e.key("enter", Some("\n"), false, true), Key::Enter);
        e.lines(true);
        assert_eq!(e.key("enter", Some("\n"), false, true), Key::Edited);
        e.insert("f\tg\nh");
        assert_eq!(e.text(), "abcde\nf\tg\nh");
        // Enter alone stays the page's, and setting the text keeps what the field takes.
        assert_eq!(e.key("enter", Some("\n"), false, false), Key::Enter);
        e.set("x".into());
        e.insert("\n");
        assert_eq!(e.text(), "x\n");
        assert_eq!(pasted_lines("a\r\n  b\r\n\n"), "a\n  b");
    }

    #[test]
    fn what_is_not_seen_is_drawn_as_a_mark_or_as_a_space() {
        let marks: String = "a b\tc\nd\r\u{a0}".chars().map(|c| drawn(c, true).0).collect();
        assert_eq!(marks, "a·b→c↵d␍␣");
        assert_eq!((drawn(' ', true).1, drawn('a', true).1), (true, false));
        let plain: String = "a b\tc\nd".chars().map(|c| drawn(c, false).0).collect();
        assert_eq!(plain, "a b c d");
    }

    #[test]
    fn a_paragraph_breaks_after_a_space_or_inside_a_word_that_is_too_long() {
        // Every character is 5 wide.
        let lines = |text: &str, width: f32| {
            let chars: Vec<char> = text.chars().collect();
            let edges: Vec<f32> = (0..=chars.len()).map(|i| i as f32 * 5.).collect();
            let parts: Vec<String> = breaks(&chars, &edges, width).into_iter().map(|(from, to)| chars[from..to].iter().collect()).collect();
            parts
        };
        assert_eq!(lines("one two three", 40.), ["one two ", "three"]);
        assert_eq!(lines("abcdefghij kl", 20.), ["abcd", "efgh", "ij ", "kl"]);
        // The space that ends a line stands past the width; a second one does not.
        assert_eq!(lines("abcd efgh", 20.), ["abcd ", "efgh"]);
        assert_eq!(lines("abcd  ef", 20.), ["abcd ", " ef"]);
        assert_eq!(lines("", 20.), [""]);
        assert_eq!(lines("ab\n", 10.), ["ab\n"]);
    }

    #[test]
    fn the_caret_keeps_to_its_line_in_an_open_field() {
        let look = Open { font: gpui::font("x"), size: px(12.), width: px(80.), marks: true };
        // "one two " / "three\n" / "four"
        let wrap = Wrap { text: "one two three\nfour".into(), look, lines: vec![(0, 8), (8, 14), (14, 18)] };
        assert_eq!((wrap.row_of(0), wrap.row_of(7), wrap.row_of(8), wrap.row_of(13), wrap.row_of(14), wrap.row_of(18)), (0, 0, 1, 1, 2, 2));
        // The last place of a line is before its space or its line end; of the last line, its end.
        assert_eq!((wrap.ends(0), wrap.ends(1), wrap.ends(2)), ((0, 7), (8, 13), (14, 18)));
        let mut e = edit("one two three\nfour");
        e.wrap = Some(wrap);
        e.place(10);
        e.key("home", None, false, false);
        assert_eq!(e.caret(), 8);
        e.key("end", None, false, true);
        assert_eq!((e.anchor(), e.caret()), (8, 13));
        // Lines of another text are not this text's: Home and End are the whole field's again.
        e.insert("!");
        e.key("home", None, false, false);
        assert_eq!(e.caret(), 0);
        e.key("end", None, false, false);
        assert_eq!(e.caret(), e.count());
    }

    #[test]
    fn the_wheel_scrolls_an_open_field_by_whole_lines() {
        let look = Open { font: gpui::font("x"), size: px(12.), width: px(80.), marks: false };
        let text = "a\n".repeat(19);
        let lines = (0..20).map(|i| (i * 2, (i * 2 + 2).min(38))).collect();
        let mut e = edit(&text);
        e.wrap = Some(Wrap { text, look, lines });
        assert!(!e.wheel(-LINE / 2.));
        assert!(e.wheel(-LINE / 2.));
        assert_eq!(e.top, 1);
        assert!(e.wheel(-LINE * 100.));
        assert_eq!(e.top, 20 - LINES);
        assert!(e.wheel(LINE * 100.));
        assert_eq!(e.top, 0);
        assert!(!e.wheel(LINE));
    }

    #[test]
    fn the_view_follows_the_caret() {
        let mut e = edit(&"é".repeat(100));
        let (before, sel, after, _) = e.view(false);
        assert_eq!((before.chars().count(), sel.len(), after.len()), (38, 0, 0));
        e.key("home", None, false, false);
        assert_eq!(e.view(false).2.chars().count(), 38);
        assert_eq!(e.view(true).1.chars().count(), 38);
    }
}
