//! Pointer interaction on the spread, in spread millimeters (`mm_per_px` converts the screen
//! sizes of handles and catch zones): selecting frames, the move handle and the 8 resize
//! handles of the selected frame, drawing a new frame on the grid, moving the photo inside its
//! frame (Shift/Alt + drag, Shift + wheel), dragging photos to other frames, and the overlay
//! the canvas draws (frames, grid, drag preview, caret).

use crate::controller::{CanvasMode, Controller, DragPayload};
use lumaprint_geom::{RectMm, frame_pan_after_drag, frame_zoom_after_wheel, place_image_in_frame};
use lumazine_doc::{BleedEdges, GridRect, ImageFit, ImageSlot, SlotId};
use lumazine_engine::ZineCommand;
use lumazine_grid::{
    GridHandle, SolvedSpreadLayout, grid_move_candidate, grid_resize_candidate,
    is_gutter_crossing_allowed, project_grid_rect_mm, snap_point_mm_to_grid_cell,
    solve_spread_layout,
};
use serde_json::{Value, json};

/// Catch radius around each handle in screen pixels (as `lumaprint_ui_kit`).
pub const HANDLE_HIT_RADIUS_PX: f64 = 14.0;
/// Catch band on each side of a frame edge in screen pixels.
pub const EDGE_HIT_BAND_PX: f64 = 7.0;
/// Move handle: size and distance above the frame in screen pixels.
pub const MOVE_HANDLE_SIZE_PX: (f64, f64) = (30.0, 22.0);
const MOVE_HANDLE_OFFSET_PX: f64 = 21.0;

/// Keys held during a pointer event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// A drag on the canvas that the model follows.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasDrag {
    Resize {
        slot: SlotId,
        is_text: bool,
        orig: GridRect,
        handle: GridHandle,
        preview: GridRect,
    },
    Move {
        slot: SlotId,
        is_text: bool,
        orig: GridRect,
        orig_rect_mm: RectMm,
        grab_mm: (f64, f64),
        preview: GridRect,
    },
    Create {
        anchor: (u8, u8),
        preview: GridRect,
    },
    /// The photo moves inside its frame.
    Pan {
        slot: SlotId,
        last: (f64, f64),
    },
    /// Text is selected in the edited frame.
    TextSelect,
}

/// How a drag starts.
#[derive(Debug, Clone, PartialEq)]
pub enum DragStart {
    None,
    /// The model follows the drag (`drag_move`, `drag_end`); the cursor to show.
    Internal {
        cursor: &'static str,
    },
    /// A platform drag and drop of the payload (a photo to another frame or the pool).
    DragAndDrop(DragPayload),
}

/// Cursor name of a handle.
fn handle_cursor(h: GridHandle) -> &'static str {
    match h {
        GridHandle::Nw | GridHandle::Se => "nwse",
        GridHandle::Ne | GridHandle::Sw => "nesw",
        GridHandle::N | GridHandle::S => "ns",
        GridHandle::W | GridHandle::E => "ew",
    }
}

fn contains(r: RectMm, p: (f64, f64)) -> bool {
    p.0 >= r.x_mm && p.0 <= r.x_mm + r.width_mm && p.1 >= r.y_mm && p.1 <= r.y_mm + r.height_mm
}

fn rect_json(r: RectMm) -> Value {
    json!([r.x_mm, r.y_mm, r.width_mm, r.height_mm])
}

/// The handle of frame `r` under `pos`: the nearest handle within the catch radius, else a
/// corner or edge within the catch band (sizes in screen pixels, converted with `mm_per_px`).
#[must_use]
pub fn hit_handle(r: RectMm, pos: (f64, f64), mm_per_px: f64) -> Option<GridHandle> {
    let radius = HANDLE_HIT_RADIUS_PX * mm_per_px;
    let band = EDGE_HIT_BAND_PX * mm_per_px;
    let best = GridHandle::ALL
        .into_iter()
        .map(|h| {
            let (x, y) = h.position(r);
            (((pos.0 - x).powi(2) + (pos.1 - y).powi(2)).sqrt(), h)
        })
        .filter(|(d, _)| *d <= radius)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, h)) = best {
        return Some(h);
    }
    let (l, t, rr, b) = (r.x_mm, r.y_mm, r.x_mm + r.width_mm, r.y_mm + r.height_mm);
    if pos.0 < l - band || pos.0 > rr + band || pos.1 < t - band || pos.1 > b + band {
        return None;
    }
    let near_left = (pos.0 - l).abs() <= band;
    let near_right = (pos.0 - rr).abs() <= band;
    let near_top = (pos.1 - t).abs() <= band;
    let near_bottom = (pos.1 - b).abs() <= band;
    match (near_left, near_right, near_top, near_bottom) {
        (true, _, true, _) => Some(GridHandle::Nw),
        (_, true, true, _) => Some(GridHandle::Ne),
        (true, _, _, true) => Some(GridHandle::Sw),
        (_, true, _, true) => Some(GridHandle::Se),
        (true, _, _, _) => Some(GridHandle::W),
        (_, true, _, _) => Some(GridHandle::E),
        (_, _, true, _) => Some(GridHandle::N),
        (_, _, _, true) => Some(GridHandle::S),
        _ => None,
    }
}

/// The move handle of frame `r` (spread mm): above the frame, or inside its top when the frame
/// starts too close to the top of the spread.
#[must_use]
pub fn move_handle_rect(r: RectMm, mm_per_px: f64) -> RectMm {
    let off = MOVE_HANDLE_OFFSET_PX * mm_per_px;
    let cy = if r.y_mm >= 28.0 * mm_per_px {
        r.y_mm - off
    } else {
        (r.y_mm + off).min(r.y_mm + r.height_mm * 0.5)
    };
    let (w, h) = (
        MOVE_HANDLE_SIZE_PX.0 * mm_per_px,
        MOVE_HANDLE_SIZE_PX.1 * mm_per_px,
    );
    RectMm::new(r.x_mm + r.width_mm * 0.5 - w * 0.5, cy - h * 0.5, w, h)
}

/// The move handle with its catch margin (6 px).
fn move_handle_hit(r: RectMm, pos: (f64, f64), mm_per_px: f64) -> bool {
    let m = move_handle_rect(r, mm_per_px);
    let e = 6.0 * mm_per_px;
    contains(
        RectMm::new(
            m.x_mm - e,
            m.y_mm - e,
            m.width_mm + 2.0 * e,
            m.height_mm + 2.0 * e,
        ),
        pos,
    )
}

/// Where the photo of `slot` is drawn inside frame `frame`, and whether it overflows the frame
/// horizontally / vertically (`None` without a loaded photo).
pub(crate) fn photo_placement(
    ctrl: &Controller,
    slot: &ImageSlot,
    frame: RectMm,
) -> Option<(RectMm, (bool, bool))> {
    let (buf, _) = ctrl.session.loaded_images.get(&slot.asset_id?)?;
    let (w, h) = if slot.rotation_quarter_turns % 2 == 1 {
        (buf.height, buf.width)
    } else {
        (buf.width, buf.height)
    };
    let p = place_image_in_frame(
        frame,
        f64::from(w) / f64::from(h.max(1)),
        slot.fit == ImageFit::Fill,
        f64::from(slot.zoom),
        (f64::from(slot.pan_x), f64::from(slot.pan_y)),
        slot.align,
    );
    Some((p.draw_rect, p.overflows()))
}

impl Controller {
    fn solved(&self) -> Option<SolvedSpreadLayout> {
        if self.mode != CanvasMode::Spread {
            return None;
        }
        solve_spread_layout(&self.session.project, self.active_spread)
    }

    /// The selected frame with its handles: the selected image frame or the edited text frame.
    fn handle_target(
        &self,
        solved: &SolvedSpreadLayout,
    ) -> Option<(SlotId, bool, GridRect, RectMm)> {
        let spread = self.session.project.spreads.get(self.active_spread)?;
        if let Some(id) = self.selected_slot {
            let r = solved.image_rects.iter().find(|r| r.slot_id == id)?;
            let s = spread.find_image_slot(id)?;
            return Some((id, false, s.grid, r.rect_mm));
        }
        let id = self.editing_text?;
        let r = solved.text_rects.iter().find(|r| r.slot_id == id)?;
        let s = spread.find_text_slot(id)?;
        Some((id, true, s.grid, r.rect_mm))
    }

    /// The image frame under `pos` (later frames lie above earlier ones).
    fn image_at(solved: &SolvedSpreadLayout, pos: (f64, f64)) -> Option<(SlotId, RectMm)> {
        solved
            .image_rects
            .iter()
            .rev()
            .find(|r| contains(r.rect_mm, pos))
            .map(|r| (r.slot_id, r.rect_mm))
    }

    fn text_at(solved: &SolvedSpreadLayout, pos: (f64, f64)) -> Option<SlotId> {
        solved
            .text_rects
            .iter()
            .rev()
            .find(|r| contains(r.rect_mm, pos))
            .map(|r| r.slot_id)
    }

    fn cell_at(&self, pos: (f64, f64)) -> (u8, u8) {
        let p = &self.session.project;
        snap_point_mm_to_grid_cell(
            pos.0,
            pos.1,
            &p.geometry,
            p.effective_margins(self.active_spread),
            p.page_grid_cols,
            p.page_grid_rows,
        )
    }

    /// Cursor for the pointer at `pos` without a button: the handles of the selected frame,
    /// the text caret in the edited frame, a hand over a photo with Shift/Alt.
    #[must_use]
    pub fn hover_cursor(&self, pos: (f64, f64), mods: Modifiers, mm_per_px: f64) -> &'static str {
        let Some(solved) = self.solved() else {
            return "";
        };
        if let Some((_, is_text, _, r)) = self.handle_target(&solved) {
            if move_handle_hit(r, pos, mm_per_px) {
                return "grab";
            }
            if let Some(h) = hit_handle(r, pos, mm_per_px) {
                return handle_cursor(h);
            }
            if is_text && contains(r, pos) {
                return "text";
            }
        }
        if (mods.shift || mods.alt)
            && let Some((id, _)) = Self::image_at(&solved, pos)
            && self.image_slot(id).is_some_and(|s| s.asset_id.is_some())
        {
            return "grab";
        }
        ""
    }

    /// Whether the pointer at `pos` is on a handle of the selected frame (to draw it larger).
    #[must_use]
    pub fn hovered_handle(&self, pos: (f64, f64), mm_per_px: f64) -> Option<GridHandle> {
        let solved = self.solved()?;
        let (_, _, _, r) = self.handle_target(&solved)?;
        hit_handle(r, pos, mm_per_px).filter(|h| {
            let (x, y) = h.position(r);
            ((pos.0 - x).powi(2) + (pos.1 - y).powi(2)).sqrt() <= HANDLE_HIT_RADIUS_PX * mm_per_px
        })
    }

    /// A click (press and release without moving) at `pos`.
    pub fn click(&mut self, pos: (f64, f64), mods: Modifiers, mm_per_px: f64) {
        let Some(solved) = self.solved() else {
            return;
        };
        // The active page (target of the page layouts) is the clicked half.
        let spread_w = solved.spread_width_mm;
        if (0.0..=spread_w).contains(&pos.0) && (0.0..=solved.spread_height_mm).contains(&pos.1) {
            self.active_side = if pos.0 < spread_w * 0.5 {
                lumazine_grid::PageSide::Left
            } else {
                lumazine_grid::PageSide::Right
            };
        }
        if let Some((_, _, _, r)) = self.handle_target(&solved)
            && (move_handle_hit(r, pos, mm_per_px) || hit_handle(r, pos, mm_per_px).is_some())
        {
            self.touch();
            return;
        }
        // In the edited frame the click places the caret.
        if self.text_press(pos, mods.shift) {
            return;
        }
        if let Some(id) = Self::text_at(&solved, pos) {
            self.edit_text(id);
            self.text_press(pos, false);
        } else if let Some((id, _)) = Self::image_at(&solved, pos) {
            self.select_slot(Some(id));
        } else {
            self.clear_selection();
        }
    }

    /// A double click: selects a word in the edited frame, or makes an empty image frame a
    /// text frame.
    pub fn double_click(&mut self, pos: (f64, f64)) {
        let Some(solved) = self.solved() else {
            return;
        };
        if self.text_select_word(pos) {
            return;
        }
        if Self::text_at(&solved, pos).is_some() {
            return;
        }
        if let Some((id, _)) = Self::image_at(&solved, pos)
            && self.is_empty_image_slot(id)
        {
            self.turn_into_text_frame(id, String::new());
        }
    }

    /// A drag that started at `pos` (the press position).
    pub fn drag_start(&mut self, pos: (f64, f64), mods: Modifiers, mm_per_px: f64) -> DragStart {
        self.drag = None;
        let Some(solved) = self.solved() else {
            return DragStart::None;
        };
        // 1. Move and resize handles of the selected frame win over everything below them.
        if let Some((slot, is_text, orig, r)) = self.handle_target(&solved) {
            if move_handle_hit(r, pos, mm_per_px) {
                self.drag = Some(CanvasDrag::Move {
                    slot,
                    is_text,
                    orig,
                    orig_rect_mm: r,
                    grab_mm: pos,
                    preview: orig,
                });
                return DragStart::Internal { cursor: "grabbing" };
            }
            if let Some(handle) = hit_handle(r, pos, mm_per_px) {
                self.drag = Some(CanvasDrag::Resize {
                    slot,
                    is_text,
                    orig,
                    handle,
                    preview: orig,
                });
                return DragStart::Internal {
                    cursor: handle_cursor(handle),
                };
            }
        }
        // 2. Dragging in the edited text frame selects text.
        if self.text_press(pos, false) {
            self.drag = Some(CanvasDrag::TextSelect);
            return DragStart::Internal { cursor: "text" };
        }
        // 3. A photo: Shift/Alt moves it inside its frame, otherwise it is dragged to another
        //    frame. An empty frame moves on the grid.
        if let Some((id, rect)) = Self::image_at(&solved, pos) {
            let Some(slot) = self.image_slot(id).cloned() else {
                return DragStart::None;
            };
            if slot.asset_id.is_some() {
                if mods.shift || mods.alt {
                    self.selected_slot = Some(id);
                    self.editing_text = None;
                    self.begin_gesture();
                    self.drag = Some(CanvasDrag::Pan {
                        slot: id,
                        last: pos,
                    });
                    self.touch();
                    return DragStart::Internal { cursor: "grabbing" };
                }
                return DragStart::DragAndDrop(DragPayload::SlotImage {
                    spread: self.active_spread,
                    slot: id,
                });
            }
            self.selected_slot = Some(id);
            self.editing_text = None;
            self.drag = Some(CanvasDrag::Move {
                slot: id,
                is_text: false,
                orig: slot.grid,
                orig_rect_mm: rect,
                grab_mm: pos,
                preview: slot.grid,
            });
            self.touch();
            return DragStart::Internal { cursor: "grabbing" };
        }
        // 4. On empty paper (not in a text frame) a new image frame is drawn on the grid.
        let inside = (0.0..=solved.spread_width_mm).contains(&pos.0)
            && (0.0..=solved.spread_height_mm).contains(&pos.1);
        if inside && Self::text_at(&solved, pos).is_none() {
            let cell = self.cell_at(pos);
            self.drag = Some(CanvasDrag::Create {
                anchor: cell,
                preview: GridRect::new(cell.0, cell.1, 1, 1),
            });
            self.touch();
            return DragStart::Internal {
                cursor: "crosshair",
            };
        }
        DragStart::None
    }

    /// The pointer moved to `pos` during an internal drag.
    pub fn drag_move(&mut self, pos: (f64, f64)) {
        let Some(mut drag) = self.drag.clone() else {
            return;
        };
        let p = &self.session.project;
        let (cols, rows) = (p.page_grid_cols, p.page_grid_rows);
        let allow_gutter = is_gutter_crossing_allowed(p, self.active_spread);
        let (cc, cr) = self.cell_at(pos);
        match &mut drag {
            CanvasDrag::Resize {
                orig,
                handle,
                preview,
                ..
            } => {
                *preview = grid_resize_candidate(*orig, *handle, cc, cr, cols, rows, allow_gutter);
            }
            CanvasDrag::Move {
                orig,
                orig_rect_mm,
                grab_mm,
                preview,
                ..
            } => {
                *preview = grid_move_candidate(
                    *orig,
                    *orig_rect_mm,
                    *grab_mm,
                    pos,
                    &p.geometry,
                    p.effective_margins(self.active_spread),
                    cols,
                    rows,
                    allow_gutter,
                );
            }
            CanvasDrag::Create { anchor, preview } => {
                let max_c = cols.saturating_mul(2);
                let c0 = anchor.0.min(cc);
                let c1 = anchor.0.max(cc).saturating_add(1).min(max_c);
                let r0 = anchor.1.min(cr);
                let r1 = anchor.1.max(cr).saturating_add(1).min(rows);
                let candidate = GridRect::new(
                    c0,
                    r0,
                    c1.saturating_sub(c0).max(1),
                    r1.saturating_sub(r0).max(1),
                );
                if allow_gutter || !candidate.crosses_gutter(cols) {
                    *preview = candidate;
                }
            }
            CanvasDrag::Pan { slot, last } => {
                let delta = (pos.0 - last.0, pos.1 - last.1);
                *last = pos;
                let id = *slot;
                self.drag = Some(drag);
                self.pan_photo(id, delta);
                return;
            }
            CanvasDrag::TextSelect => {
                self.text_drag(pos);
                return;
            }
        }
        self.drag = Some(drag);
        self.touch();
    }

    /// Moves the photo of frame `id` by `delta_mm` inside its frame.
    fn pan_photo(&mut self, id: SlotId, delta_mm: (f64, f64)) {
        let Some(solved) = self.solved() else {
            return;
        };
        let Some(frame) = solved
            .image_rects
            .iter()
            .find(|r| r.slot_id == id)
            .map(|r| r.rect_mm)
        else {
            return;
        };
        let Some(slot) = self.image_slot(id).cloned() else {
            return;
        };
        let Some((_, overflows)) = photo_placement(self, &slot, frame) else {
            return;
        };
        if !(overflows.0 || overflows.1) {
            return;
        }
        let (x, y) = frame_pan_after_drag(
            (f64::from(slot.pan_x), f64::from(slot.pan_y)),
            (
                delta_mm.0 / frame.width_mm.max(0.1),
                delta_mm.1 / frame.height_mm.max(0.1),
            ),
            f64::from(slot.zoom),
            overflows,
        );
        let spread = self.active_spread;
        self.set_slot_view(spread, &slot, |v| {
            v.pan_x = x as f32;
            v.pan_y = y as f32;
        });
    }

    /// The internal drag ended: commits the new frame place, size or frame.
    pub fn drag_end(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let spread_index = self.active_spread;
        match drag {
            CanvasDrag::Resize {
                slot,
                is_text,
                orig,
                preview,
                ..
            }
            | CanvasDrag::Move {
                slot,
                is_text,
                orig,
                preview,
                ..
            } => {
                if preview != orig {
                    self.exec(if is_text {
                        ZineCommand::ResizeTextSlot {
                            spread_index,
                            slot_id: slot,
                            new_grid: preview,
                        }
                    } else {
                        ZineCommand::ResizeImageSlot {
                            spread_index,
                            slot_id: slot,
                            new_grid: preview,
                        }
                    });
                }
            }
            CanvasDrag::Create { preview, .. } => {
                if self.exec(ZineCommand::AddImageSlot {
                    spread_index,
                    grid: preview,
                }) {
                    let last = self
                        .session
                        .project
                        .spreads
                        .get(spread_index)
                        .and_then(|s| s.image_slots.last())
                        .map(|s| s.id);
                    self.select_slot(last);
                }
            }
            CanvasDrag::Pan { .. } => self.end_gesture(),
            CanvasDrag::TextSelect => {}
        }
        self.touch();
    }

    /// `Shift` + wheel over a photo: zooms it inside its frame by `steps` (positive: in).
    pub fn wheel(&mut self, pos: (f64, f64), steps: f64, mods: Modifiers) -> bool {
        if !mods.shift || mods.ctrl || steps.abs() < 0.01 {
            return false;
        }
        let Some(solved) = self.solved() else {
            return false;
        };
        let Some((id, _)) = Self::image_at(&solved, pos) else {
            return false;
        };
        let Some(slot) = self
            .image_slot(id)
            .cloned()
            .filter(|s| s.asset_id.is_some())
        else {
            return false;
        };
        let (zoom, (x, y)) = frame_zoom_after_wheel(
            f64::from(slot.zoom),
            (f64::from(slot.pan_x), f64::from(slot.pan_y)),
            slot.fit == ImageFit::Fill,
            steps,
        );
        self.selected_slot = Some(id);
        self.editing_text = None;
        let spread = self.active_spread;
        self.set_slot_view(spread, &slot, |v| {
            v.zoom = zoom as f32;
            v.pan_x = x as f32;
            v.pan_y = y as f32;
        })
    }

    /// The frame under a right click at `pos`: `{slot, kind: "text"|"image", empty}` (an image
    /// frame gets selected), or null.
    pub fn context_at(&mut self, pos: (f64, f64)) -> Value {
        let Some(solved) = self.solved() else {
            return Value::Null;
        };
        if let Some(id) = Self::text_at(&solved, pos) {
            let empty = self.text_slot(id).is_some_and(|s| s.text.trim().is_empty());
            let visible = self.text_slot(id).is_some_and(|s| s.visible);
            return json!({ "slot": id.0, "kind": "text", "empty": empty, "visible": visible });
        }
        if let Some((id, _)) = Self::image_at(&solved, pos) {
            self.select_slot(Some(id));
            return json!({ "slot": id.0, "kind": "image", "empty": self.is_empty_image_slot(id) });
        }
        Value::Null
    }

    /// The image frame of the active spread under `pos` (a drop target).
    #[must_use]
    pub fn frame_at(&self, pos: (f64, f64)) -> Option<SlotId> {
        let solved = self.solved()?;
        Self::image_at(&solved, pos).map(|(id, _)| id)
    }

    /// What the canvas draws over the rendered spread (all in spread mm): frames, grid, drag
    /// preview, caret and selection. See the module docs of `vm` for the fields.
    #[must_use]
    pub fn overlay(&self, mm_per_px: f64) -> Value {
        let Some(solved) = self.solved() else {
            return Value::Null;
        };
        let p = &self.session.project;
        let Some(spread) = p.spreads.get(self.active_spread) else {
            return Value::Null;
        };
        let mut frames = Vec::new();
        for (index, r) in solved.image_rects.iter().enumerate() {
            let Some(slot) = spread.find_image_slot(r.slot_id) else {
                continue;
            };
            let photo = photo_placement(self, slot, r.rect_mm).map(|(d, _)| rect_json(d));
            frames.push(json!({
                "slot": r.slot_id.0,
                "kind": "image",
                "index": index + 1,
                "rect": rect_json(r.rect_mm),
                "photo": photo,
                "empty": slot.asset_id.is_none(),
                "selected": self.selected_slot == Some(r.slot_id),
            }));
        }
        for r in &solved.text_rects {
            let Some(slot) = spread.find_text_slot(r.slot_id) else {
                continue;
            };
            frames.push(json!({
                "slot": r.slot_id.0,
                "kind": "text",
                "rect": rect_json(r.rect_mm),
                "empty": slot.text.is_empty(),
                "editing": self.editing_text == Some(r.slot_id),
                "visible": slot.visible,
                "align": slot.align,
                "key": crate::images::text_box_key(slot, r.rect_mm),
            }));
        }
        let selection = self.handle_target(&solved).map(|(slot, is_text, _, r)| {
            json!({
                "slot": slot.0,
                "kind": if is_text { "text" } else { "image" },
                "rect": rect_json(r),
                "move_handle": rect_json(move_handle_rect(r, mm_per_px)),
            })
        });
        let preview = self.drag.as_ref().and_then(|d| {
            let (grid, kind) = match d {
                CanvasDrag::Resize {
                    preview, is_text, ..
                }
                | CanvasDrag::Move {
                    preview, is_text, ..
                } => (*preview, if *is_text { "text" } else { "image" }),
                CanvasDrag::Create { preview, .. } => (*preview, "create"),
                _ => return None,
            };
            let r = project_grid_rect_mm(
                grid,
                BleedEdges::NONE,
                &p.geometry,
                p.effective_margins(self.active_spread),
                p.page_grid_cols,
                p.page_grid_rows,
            );
            Some(json!({
                "rect": rect_json(r),
                "kind": kind,
                "label": format!("{}×{}", grid.col_span, grid.row_span),
            }))
        });
        let grid = self.show_grid.then(|| {
            let margins = p.effective_margins(self.active_spread);
            let (cols, rows) = (p.page_grid_cols.max(1), p.page_grid_rows.max(1));
            let pages: Vec<Value> = (0..2u8)
                .map(|page| {
                    let cells: Vec<Value> = (0..cols)
                        .flat_map(|c| (0..rows).map(move |r| (c, r)))
                        .map(|(c, r)| {
                            rect_json(project_grid_rect_mm(
                                GridRect::new(page * cols + c, r, 1, 1),
                                BleedEdges::NONE,
                                &p.geometry,
                                margins,
                                cols,
                                rows,
                            ))
                        })
                        .collect();
                    json!({ "cols": cols, "rows": rows, "cells": cells })
                })
                .collect();
            json!({ "style": self.settings.grid_view_style, "pages": pages })
        });
        json!({
            "size_mm": [solved.spread_width_mm, solved.spread_height_mm],
            "spine_x": solved.spread_width_mm * 0.5,
            "center_spread": p.is_center_spread(self.active_spread),
            "active_side": self.active_side,
            "show_guides": self.show_guides,
            "frames": frames,
            "selection": selection,
            "preview": preview,
            "grid": grid,
            "caret": self.text_caret_view(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SharedSettings;

    const PX: f64 = 0.25; // 4 px per mm

    fn ctrl() -> Controller {
        let mut c = Controller::with_settings(SharedSettings::default());
        c.select_spread(1);
        c
    }

    fn frame(c: &Controller, i: usize) -> (SlotId, RectMm) {
        let s = solve_spread_layout(&c.session.project, c.active_spread).unwrap();
        (s.image_rects[i].slot_id, s.image_rects[i].rect_mm)
    }

    fn center(r: RectMm) -> (f64, f64) {
        (r.x_mm + r.width_mm * 0.5, r.y_mm + r.height_mm * 0.5)
    }

    #[test]
    fn handles_win_over_edges_and_edges_have_a_band() {
        let r = RectMm::new(100.0, 100.0, 200.0, 100.0);
        assert_eq!(hit_handle(r, (110.0, 108.0), 1.0), Some(GridHandle::Nw));
        assert_eq!(hit_handle(r, (200.0, 95.0), 1.0), Some(GridHandle::N));
        assert_eq!(hit_handle(r, (150.0, 205.0), 1.0), Some(GridHandle::S));
        assert_eq!(hit_handle(r, (305.0, 130.0), 1.0), Some(GridHandle::E));
        assert_eq!(hit_handle(r, (200.0, 150.0), 1.0), None);
        assert_eq!(hit_handle(r, (320.0, 150.0), 1.0), None);
    }

    #[test]
    fn click_selects_and_clears() {
        let mut c = ctrl();
        let (id, r) = frame(&c, 0);
        c.click(center(r), Modifiers::default(), PX);
        assert_eq!(c.selected_slot, Some(id));
        c.click((-50.0, -50.0), Modifiers::default(), PX);
        assert_eq!(c.selected_slot, None);
    }

    #[test]
    fn empty_frame_moves_on_the_grid_and_undo_restores_it() {
        let mut c = ctrl();
        let (id, _) = frame(&c, 0);
        c.exec(ZineCommand::ResizeImageSlot {
            spread_index: 1,
            slot_id: id,
            new_grid: GridRect::new(0, 0, 6, 6),
        });
        let (_, r) = frame(&c, 0);
        let start = center(r);
        assert_eq!(
            c.drag_start(start, Modifiers::default(), PX),
            DragStart::Internal { cursor: "grabbing" }
        );
        let before = c.image_slot(id).unwrap().grid;
        c.drag_move((start.0 + 30.0, start.1));
        assert!(c.overlay(PX)["preview"]["rect"].is_array());
        c.drag_end();
        assert_ne!(c.image_slot(id).unwrap().grid, before);
        c.undo();
        assert_eq!(c.image_slot(id).unwrap().grid, before);
    }

    #[test]
    fn handle_resizes_the_selected_frame() {
        let mut c = ctrl();
        let (id, r) = frame(&c, 0);
        c.select_slot(Some(id));
        let se = (r.x_mm + r.width_mm, r.y_mm + r.height_mm);
        assert!(matches!(
            c.drag_start(se, Modifiers::default(), PX),
            DragStart::Internal { cursor: "nwse" }
        ));
        let before = c.image_slot(id).unwrap().grid;
        c.drag_move((se.0 - 25.0, se.1 - 25.0));
        c.drag_end();
        let after = c.image_slot(id).unwrap().grid;
        assert!(after.col_span < before.col_span || after.row_span < before.row_span);
    }

    #[test]
    fn drawing_on_empty_paper_adds_a_frame() {
        let mut c = ctrl();
        // Remove the frames of the left page, then draw there.
        let (id, r) = frame(&c, 0);
        c.delete_frame(id);
        let n = c.session.project.spreads[1].image_slots.len();
        let start = (r.x_mm + 2.0, r.y_mm + 2.0);
        assert!(matches!(
            c.drag_start(start, Modifiers::default(), PX),
            DragStart::Internal {
                cursor: "crosshair"
            }
        ));
        c.drag_move((start.0 + 30.0, start.1 + 30.0));
        c.drag_end();
        assert_eq!(c.session.project.spreads[1].image_slots.len(), n + 1);
        assert!(c.selected_slot.is_some());
    }

    #[test]
    fn double_click_makes_an_empty_frame_a_text_frame() {
        let mut c = ctrl();
        let (id, r) = frame(&c, 0);
        c.double_click(center(r));
        assert_eq!(c.editing_text, Some(id));
        assert!(c.text_slot(id).is_some());
        let ov = c.overlay(PX);
        assert_eq!(ov["selection"]["kind"], "text");
        assert!(ov["caret"]["caret"].is_array());
        assert_eq!(c.hover_cursor(center(r), Modifiers::default(), PX), "text");
    }

    #[test]
    fn overlay_lists_frames_and_grid() {
        let mut c = ctrl();
        c.show_grid = true;
        let ov = c.overlay(PX);
        assert!(!ov["frames"].as_array().unwrap().is_empty());
        let cells = ov["grid"]["pages"][0]["cells"].as_array().unwrap().len();
        assert_eq!(
            cells,
            usize::from(c.session.project.page_grid_cols)
                * usize::from(c.session.project.page_grid_rows)
        );
        c.mode = CanvasMode::Sheets;
        assert!(c.overlay(PX).is_null());
    }
}
