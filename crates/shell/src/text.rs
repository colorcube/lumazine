//! Editing a text frame on the page: caret and selection (keyboard and mouse), typing,
//! clipboard texts and the caret / selection rectangles for the canvas. The text is laid out
//! by `lumaprint-text` exactly as it prints.

use crate::controller::Controller;
use lumaprint_geom::RectMm;
use lumaprint_text::{BoxRect, Motion, TextCursor, TextGeometry};
use lumazine_doc::{SlotId, TextSlot};
use lumazine_engine::ZineCommand;
use lumazine_grid::solve_spread_layout;
use serde_json::{Value, json};

/// Caret and selection of the edited text frame.
#[derive(Debug, Clone, Default)]
pub struct TextState {
    pub slot: Option<SlotId>,
    pub cursor: TextCursor,
    /// The last change was typing: the next keystroke joins its undo step.
    pub typing: bool,
    pub typing_gesture: u64,
}

impl TextState {
    /// Caret at byte `index` of frame `slot`.
    pub fn start(&mut self, slot: SlotId, index: usize) {
        self.slot = Some(slot);
        self.cursor = TextCursor::at(index);
        self.typing = false;
    }

    /// Keeps the caret inside `text`.
    pub fn clamp(&mut self, text: Option<&str>) {
        if let Some(text) = text {
            self.cursor.clamp_to(text);
        }
    }
}

/// A key of the text editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Backspace,
    Delete,
    Enter,
    SelectAll,
    Escape,
}

impl TextKey {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Left" => Self::Left,
            "Right" => Self::Right,
            "Up" => Self::Up,
            "Down" => Self::Down,
            "Home" => Self::Home,
            "End" => Self::End,
            "Backspace" => Self::Backspace,
            "Delete" => Self::Delete,
            "Enter" => Self::Enter,
            "SelectAll" => Self::SelectAll,
            "Escape" => Self::Escape,
            _ => return None,
        })
    }
}

/// Text box geometry of `slot` in a frame of `rect_mm`.
#[must_use]
pub fn layout(slot: &TextSlot, text: &str, rect_mm: RectMm) -> TextGeometry {
    let size_mm = (rect_mm.width_mm as f32, rect_mm.height_mm as f32);
    let mut s = slot.clone();
    s.text = text.to_owned();
    let style = lumazine_render::text_style(&s, size_mm);
    lumaprint_text::geometry(text, &style, size_mm)
}

fn rect_json(r: BoxRect, origin: RectMm) -> Value {
    json!([
        origin.x_mm + f64::from(r.x),
        origin.y_mm + f64::from(r.y),
        f64::from(r.w),
        f64::from(r.h)
    ])
}

impl Controller {
    /// Frame rectangle (spread mm) of text frame `id` on the active spread.
    #[must_use]
    pub fn text_rect_mm(&self, id: SlotId) -> Option<RectMm> {
        solve_spread_layout(&self.session.project, self.active_spread)?
            .text_rects
            .into_iter()
            .find(|t| t.slot_id == id)
            .map(|t| t.rect_mm)
    }

    /// The edited frame, its text and rectangle; the caret state follows the frame.
    fn edited(&mut self) -> Option<(TextSlot, RectMm)> {
        let slot = self.editing_text_slot()?.clone();
        let rect = self.text_rect_mm(slot.id)?;
        if self.text.slot != Some(slot.id) {
            self.text.start(slot.id, slot.text.len());
        }
        self.text.cursor.clamp_to(&slot.text);
        Some((slot, rect))
    }

    /// Stores the edited text as one undo step per run of typing.
    fn apply_text(&mut self, slot: &TextSlot, text: String) {
        if !self.text.typing {
            self.text.typing_gesture = self.next_gesture_id();
            self.text.typing = true;
        }
        let cursor = self.text.cursor;
        self.exec(ZineCommand::UpdateTextSlot {
            spread_index: self.active_spread,
            slot_id: slot.id,
            text,
            visible: slot.visible,
        });
        self.text.cursor = cursor;
    }

    /// Typed text: inserted into the edited frame; typing into a selected empty image frame
    /// makes it a text frame. Returns whether the text was used.
    pub fn text_input(&mut self, input: &str) -> bool {
        let clean: String = input
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        if clean.is_empty() {
            return false;
        }
        if let Some((slot, _)) = self.edited() {
            let mut text = slot.text.clone();
            self.text.cursor.insert(&mut text, &clean);
            self.apply_text(&slot, text);
            return true;
        }
        if let Some(id) = self.selected_slot
            && self.is_empty_image_slot(id)
            && !clean.trim().is_empty()
        {
            self.turn_into_text_frame(id, clean);
            return true;
        }
        false
    }

    /// A key in the edited frame (`word`: with Ctrl, `select`: with Shift). Returns whether
    /// the key was used.
    pub fn text_key(&mut self, key: TextKey, word: bool, select: bool) -> bool {
        let Some((slot, rect)) = self.edited() else {
            return false;
        };
        let motion = match key {
            TextKey::Left if word => Some(Motion::WordLeft),
            TextKey::Left => Some(Motion::Left),
            TextKey::Right if word => Some(Motion::WordRight),
            TextKey::Right => Some(Motion::Right),
            TextKey::Up => Some(Motion::Up),
            TextKey::Down => Some(Motion::Down),
            TextKey::Home if word => Some(Motion::TextStart),
            TextKey::Home => Some(Motion::LineStart),
            TextKey::End if word => Some(Motion::TextEnd),
            TextKey::End => Some(Motion::LineEnd),
            _ => None,
        };
        if let Some(motion) = motion {
            let geo = layout(&slot, &slot.text, rect);
            self.text
                .cursor
                .move_caret(&slot.text, &geo, motion, select);
            self.text.typing = false;
            self.touch();
            return true;
        }
        let mut text = slot.text.clone();
        match key {
            TextKey::Backspace => self.text.cursor.delete_backward(&mut text, word),
            TextKey::Delete => self.text.cursor.delete_forward(&mut text, word),
            TextKey::Enter => self.text.cursor.insert(&mut text, "\n"),
            TextKey::SelectAll => {
                self.text.cursor.select_all(&slot.text);
                self.touch();
                return true;
            }
            TextKey::Escape => {
                self.editing_text = None;
                self.text.typing = false;
                self.touch();
                return true;
            }
            _ => return false,
        }
        if text != slot.text {
            self.apply_text(&slot, text);
        }
        true
    }

    /// The selected text of the edited frame (for *Copy*).
    #[must_use]
    pub fn text_selection(&self) -> Option<String> {
        let slot = self.editing_text_slot()?;
        self.text.cursor.selected(&slot.text).map(str::to_string)
    }

    /// *Cut*: the selected text, removed from the frame.
    pub fn text_cut(&mut self) -> Option<String> {
        let (slot, _) = self.edited()?;
        let selected = self.text.cursor.selected(&slot.text)?.to_string();
        let mut text = slot.text.clone();
        self.text.cursor.delete_backward(&mut text, false);
        self.text.typing = false;
        self.apply_text(&slot, text);
        self.text.typing = false;
        Some(selected)
    }

    /// Mouse press at `pos` (spread mm) in the edited frame: places the caret (`extend`: moves
    /// only the caret, keeping the selection's other end). Returns whether `pos` is in the frame.
    pub fn text_press(&mut self, pos: (f64, f64), extend: bool) -> bool {
        let Some((slot, rect)) = self.edited() else {
            return false;
        };
        if !contains(rect, pos) {
            return false;
        }
        let index = hit(&slot, rect, pos);
        if extend {
            self.text.cursor.caret = index;
            self.text.cursor.preferred_x = None;
        } else {
            self.text.cursor = TextCursor::at(index);
        }
        self.text.typing = false;
        self.touch();
        true
    }

    /// Dragging from a press in the edited frame selects up to `pos`.
    pub fn text_drag(&mut self, pos: (f64, f64)) {
        let Some((slot, rect)) = self.edited() else {
            return;
        };
        let clamped = (
            pos.0.clamp(rect.x_mm, rect.x_mm + rect.width_mm),
            pos.1.clamp(rect.y_mm, rect.y_mm + rect.height_mm),
        );
        self.text.cursor.caret = hit(&slot, rect, clamped);
        self.text.cursor.preferred_x = None;
        self.touch();
    }

    /// Double click in the edited frame selects a word.
    pub fn text_select_word(&mut self, pos: (f64, f64)) -> bool {
        let Some((slot, rect)) = self.edited() else {
            return false;
        };
        if !contains(rect, pos) {
            return false;
        }
        let index = hit(&slot, rect, pos);
        self.text.cursor.select_word(&slot.text, index);
        self.touch();
        true
    }

    /// Caret and selection of the edited frame for the canvas (spread mm): `{slot, caret:
    /// [x, y, w, h], selection: [[x, y, w, h], …], color: {r, g, b}}`, or null.
    #[must_use]
    pub fn text_caret_view(&self) -> Value {
        let Some(slot) = self.editing_text_slot() else {
            return Value::Null;
        };
        let Some(rect) = self.text_rect_mm(slot.id) else {
            return Value::Null;
        };
        let mut cursor = if self.text.slot == Some(slot.id) {
            self.text.cursor
        } else {
            TextCursor::at(slot.text.len())
        };
        cursor.clamp_to(&slot.text);
        let geo = layout(slot, &slot.text, rect);
        let selection: Vec<Value> = cursor
            .selection()
            .map(|(a, b)| {
                geo.selection(a, b)
                    .into_iter()
                    .map(|r| rect_json(r, rect))
                    .collect()
            })
            .unwrap_or_default();
        json!({
            "slot": slot.id.0,
            "caret": rect_json(geo.caret(cursor.caret), rect),
            "selection": selection,
            "color": slot.color,
        })
    }
}

fn contains(r: RectMm, p: (f64, f64)) -> bool {
    p.0 >= r.x_mm && p.0 <= r.x_mm + r.width_mm && p.1 >= r.y_mm && p.1 <= r.y_mm + r.height_mm
}

fn hit(slot: &TextSlot, rect: RectMm, pos: (f64, f64)) -> usize {
    let geo = layout(slot, &slot.text, rect);
    geo.hit((pos.0 - rect.x_mm) as f32, (pos.1 - rect.y_mm) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SharedSettings;

    /// A controller editing an empty text frame on spread 1.
    fn editing() -> (Controller, SlotId) {
        let mut c = Controller::with_settings(SharedSettings::default());
        c.select_spread(1);
        let slot = c.session.project.spreads[1].image_slots[0].id;
        c.select_slot(Some(slot));
        assert!(c.text_input("Hello"));
        assert_eq!(c.editing_text, Some(slot));
        (c, slot)
    }

    fn text(c: &Controller) -> String {
        c.editing_text_slot()
            .map(|s| s.text.clone())
            .unwrap_or_default()
    }

    #[test]
    fn typing_into_an_empty_frame_makes_a_text_frame() {
        let (mut c, _) = editing();
        assert_eq!(text(&c), "Hello");
        assert!(c.text_input(" world"));
        assert_eq!(text(&c), "Hello world");
        assert!(c.text_key(TextKey::Backspace, true, false));
        assert_eq!(text(&c), "Hello ");
        assert!(c.text_key(TextKey::Enter, false, false));
        assert_eq!(text(&c), "Hello \n");
    }

    #[test]
    fn typing_is_one_undo_step_until_the_caret_moves() {
        let (mut c, _) = editing();
        c.text_input("a");
        c.text_input("b");
        c.text_key(TextKey::Left, false, false);
        c.text_input("c");
        assert_eq!(text(&c), "Helloacb");
        c.undo();
        assert_eq!(text(&c), "Helloab");
        c.undo();
        assert_eq!(text(&c), "Hello");
    }

    #[test]
    fn selection_copy_and_cut() {
        let (mut c, _) = editing();
        assert!(c.text_key(TextKey::SelectAll, false, false));
        assert_eq!(c.text_selection().as_deref(), Some("Hello"));
        c.text_key(TextKey::End, false, false);
        c.text_key(TextKey::Left, true, true);
        assert_eq!(c.text_selection().as_deref(), Some("Hello"));
        assert_eq!(c.text_cut().as_deref(), Some("Hello"));
        assert_eq!(text(&c), "");
        let view = c.text_caret_view();
        assert!(view["caret"].is_array());
        assert!(c.text_key(TextKey::Escape, false, false));
        assert_eq!(c.editing_text, None);
        assert!(c.text_caret_view().is_null());
    }

    #[test]
    fn mouse_places_the_caret_and_selects() {
        let (mut c, slot) = editing();
        let rect = c.text_rect_mm(slot).unwrap();
        let start = (rect.x_mm + 0.1, rect.y_mm + 0.5);
        assert!(c.text_press(start, false));
        assert_eq!(c.text.cursor.caret, 0);
        c.text_drag((rect.x_mm + rect.width_mm, rect.y_mm + rect.height_mm));
        assert_eq!(c.text_selection().as_deref(), Some("Hello"));
        assert!(c.text_select_word(start));
        assert_eq!(c.text_selection().as_deref(), Some("Hello"));
        assert!(!c.text_press((-5.0, -5.0), false));
    }
}
