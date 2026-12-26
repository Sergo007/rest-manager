//! Text the mouse can select and Cmd/Ctrl-C copies: table cells, messages. One selection in the
//! window at a time, kept here by the key of the text it is in, so it survives the redraws of a
//! list that rebuilds its rows. A selection stays inside one piece of text: it does not run
//! across cells or lines of a list.
//!
//! Drag to select, double-click for a word, triple-click for everything. A drag inside a
//! clickable row selects and does not click; a plain click still clicks. In a truncated cell
//! a selection that reaches the "…" copies the hidden rest too.

// Shared with gcp-log-explorer as it is, or kept whole: not every part is used here.
#![allow(dead_code)]

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, EntityId, FocusHandle, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, SharedString, StyledText, TextLayout, Window, fill, point,
};
use std::cell::RefCell;

/// How far the mouse moves with the button down before a press becomes a drag.
const DRAG: f32 = 3.;

struct Selection {
    key: SharedString,
    /// The text as given, which is what is copied.
    text: SharedString,
    /// Where what is drawn stops being `text` (truncated with "…"); `None` when all of it is drawn.
    shown_prefix: Option<usize>,
    /// Byte offsets in the drawn text.
    anchor: usize,
    head: usize,
    /// The button is down: the mouse moves the head.
    pressed: bool,
    /// The press became a selection (a drag, a double click): its release is not a click.
    moved: bool,
    start: Point<Pixels>,
}

impl Selection {
    fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// A drawn offset as an offset in `text`: past the visible part it is the end.
    fn source(&self, at: usize) -> usize {
        match self.shown_prefix {
            Some(prefix) if at > prefix => self.text.len(),
            _ => at.min(self.text.len()),
        }
    }
}

thread_local! {
    static SELECTION: RefCell<Option<Selection>> = const { RefCell::new(None) };
    /// The window's own focus: a press in text takes the focus from a text field, so that
    /// Cmd/Ctrl-C reaches the window and copies the selection instead of the field's.
    static FOCUS: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
}

/// Gives the window's focus handle, for a press in text to focus.
pub fn set_focus(handle: FocusHandle) {
    FOCUS.with(|f| *f.borrow_mut() = Some(handle));
}

/// Drops the selection; `true` when there was one to redraw.
pub fn clear() -> bool {
    SELECTION.with(|s| {
        let mut s = s.borrow_mut();
        let had = s.as_ref().is_some_and(|sel| sel.anchor != sel.head);
        if !s.as_ref().is_some_and(|sel| sel.pressed) {
            *s = None;
        }
        had
    })
}

/// The selected text, if any is selected.
pub fn selected() -> Option<String> {
    SELECTION.with(|s| {
        let s = s.borrow();
        let sel = s.as_ref()?;
        let (lo, hi) = sel.range();
        if lo == hi {
            return None;
        }
        // The viewer draws a code line's indent as no-break spaces: they copy as spaces.
        sel.text
            .get(sel.source(lo)..sel.source(hi))
            .map(|s| s.replace('\u{a0}', " "))
    })
}

/// Text that can be selected. `key` tells this text from every other drawn at the same time
/// (a table's id, row and column); `selection` is the highlight's colour.
pub fn selectable(key: impl Into<SharedString>, text: impl Into<SharedString>, selection: Hsla) -> Selectable {
    let text = text.into();
    Selectable {
        key: key.into(),
        styled: StyledText::new(text.clone()),
        text,
        color: selection,
        ibeam: true,
    }
}

pub struct Selectable {
    key: SharedString,
    text: SharedString,
    styled: StyledText,
    color: Hsla,
    ibeam: bool,
}

impl Selectable {
    /// Keeps the cursor the parent sets (a clickable row's pointer) instead of the text cursor.
    pub fn keep_cursor(mut self) -> Self {
        self.ibeam = false;
        self
    }
}

/// The byte offset in the drawn text closest to `pos`.
fn index_at(layout: &TextLayout, pos: Point<Pixels>) -> usize {
    layout.index_for_position(pos).unwrap_or_else(|i| i).min(layout.len())
}

/// The word around `at` in `text`, as byte offsets.
fn word(text: &str, at: usize) -> (usize, usize) {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '@';
    let start = text[..at]
        .char_indices()
        .rev()
        .find(|&(_, c)| !is_word(c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = text[at..]
        .char_indices()
        .find(|&(_, c)| !is_word(c))
        .map_or(text.len(), |(i, _)| at + i);
    (start, end.max(start))
}

/// Where `shown` stops being `text`, at a character boundary; `None` when they are the same.
fn shown_prefix(text: &str, shown: &str) -> Option<usize> {
    if text == shown {
        return None;
    }
    let mut prefix = 0;
    for ((i, a), b) in text.char_indices().zip(shown.chars()) {
        if a != b {
            break;
        }
        prefix = i + a.len_utf8();
    }
    Some(prefix)
}

/// Fills the rows the drawn range `lo..hi` covers.
fn paint_range(layout: &TextLayout, lo: usize, hi: usize, color: Hsla, window: &mut Window) {
    let (Some(a), Some(b)) = (layout.position_for_index(lo), layout.position_for_index(hi)) else {
        return;
    };
    let bounds = layout.bounds();
    let height = layout.line_height();
    let mut rect = |from: Point<Pixels>, to: Point<Pixels>| {
        if to.x > from.x && to.y > from.y {
            window.paint_quad(fill(Bounds::from_corners(from, to), color));
        }
    };
    if a.y == b.y {
        rect(a, point(b.x, a.y + height));
    } else {
        rect(a, point(bounds.right(), a.y + height));
        rect(point(bounds.left(), a.y + height), point(bounds.right(), b.y));
        rect(point(bounds.left(), b.y), point(b.x, b.y + height));
    }
}

fn notify(view: EntityId, window: &mut Window, cx: &mut App) {
    cx.notify(view);
    window.refresh();
}

impl Element for Selectable {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.styled.request_layout(None, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.styled.prepaint(None, inspector_id, bounds, state, window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let (key, text) = (self.key.clone(), self.text.clone());
        let range = SELECTION.with(|s| {
            s.borrow()
                .as_ref()
                .filter(|sel| sel.key == key && sel.text == text && sel.anchor != sel.head)
                .map(Selection::range)
        });
        if let Some((lo, hi)) = range {
            paint_range(&layout, lo, hi, self.color, window);
        }
        self.styled
            .paint(None, inspector_id, bounds, state, &mut (), window, cx);
        if self.ibeam {
            window.set_cursor_style(CursorStyle::IBeam, hitbox);
        }

        let view = window.current_view();
        let mine = {
            let (key, text) = (key.clone(), text.clone());
            move |sel: &Selection| sel.key == key && sel.text == text
        };

        window.on_mouse_event({
            let (hitbox, layout) = (hitbox.clone(), layout.clone());
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !hitbox.is_hovered(window) {
                    return;
                }
                let shown = layout.text();
                let at = index_at(&layout, event.position);
                let (anchor, head) = match event.click_count {
                    1 => (at, at),
                    2 => word(&shown, at),
                    _ => (0, shown.len()),
                };
                SELECTION.with(|s| {
                    *s.borrow_mut() = Some(Selection {
                        key: key.clone(),
                        text: text.clone(),
                        shown_prefix: shown_prefix(&text, &shown),
                        anchor,
                        head,
                        pressed: true,
                        moved: event.click_count > 1,
                        start: event.position,
                    })
                });
                if let Some(focus) = FOCUS.with(|f| f.borrow().clone()) {
                    window.focus(&focus, cx);
                }
                // Not stopped: a clickable row still needs the press for its click.
                notify(view, window, cx);
            }
        });

        window.on_mouse_event({
            let mine = mine.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let changed = SELECTION.with(|s| {
                    let mut s = s.borrow_mut();
                    let Some(sel) = s.as_mut().filter(|sel| mine(sel) && sel.pressed) else {
                        return false;
                    };
                    if event.pressed_button != Some(MouseButton::Left) {
                        sel.pressed = false;
                        return false;
                    }
                    if !sel.moved && (event.position - sel.start).magnitude() <= f64::from(DRAG) {
                        return false;
                    }
                    sel.moved = true;
                    let head = index_at(&layout, event.position);
                    let changed = head != sel.head;
                    sel.head = head;
                    changed
                });
                if changed {
                    notify(view, window, cx);
                }
            }
        });

        window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let selected = SELECTION.with(|s| {
                let mut s = s.borrow_mut();
                let Some(sel) = s.as_mut().filter(|sel| mine(sel) && sel.pressed) else {
                    return false;
                };
                sel.pressed = false;
                sel.moved && sel.anchor != sel.head
            });
            // A drag that selected is not a click on the row under it.
            if selected {
                cx.stop_propagation();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn words_stop_at_spaces_and_punctuation() {
        let text = "Facility 12 (pcc-athena) saved: a.b@c.io";
        assert_eq!(&text[word(text, 2).0..word(text, 2).1], "Facility");
        let (lo, hi) = word(text, 15);
        assert_eq!(&text[lo..hi], "pcc-athena");
        let (lo, hi) = word(text, text.len() - 2);
        assert_eq!(&text[lo..hi], "a.b@c.io");
        assert_eq!(word("", 0), (0, 0));
    }

    #[test]
    fn a_truncated_selection_reaching_the_ellipsis_copies_the_rest() {
        let text: SharedString = "Résident 123456".into();
        let shown = "Résident 1…";
        let prefix = shown_prefix(&text, shown);
        assert_eq!(prefix, Some("Résident 1".len()));
        let sel = Selection {
            key: "k".into(),
            text: text.clone(),
            shown_prefix: prefix,
            anchor: 0,
            head: shown.len(),
            pressed: false,
            moved: true,
            start: point(px(0.), px(0.)),
        };
        assert_eq!(sel.source(sel.head), text.len());
        assert_eq!(sel.source(3), 3);
        assert_eq!(shown_prefix("same", "same"), None);
    }
}
