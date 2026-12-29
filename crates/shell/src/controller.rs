//! The shell model: the session, what the user sees and selects, files, notices and the
//! changes of the document. Every change goes through [`Controller::exec`] (or a method that
//! calls it) and moves [`Controller::generation`], so the views know when to refresh.

use crate::canvas::CanvasDrag;
use crate::settings::{GridViewStyle, SharedSettings};
use crate::text::TextState;
use lumaprint_i18n::tr;
use lumazine_doc::{AssetId, ImageFit, ImageSlot, SlotId, TextSlot, TextStyleId, ZineProject};
use lumazine_engine::{ZineCommand, ZineSession, starter_project};
use lumazine_grid::PageSide;
use lumazine_impose::SheetSide;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What the canvas shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CanvasMode {
    /// The active spread, editable.
    #[default]
    Spread,
    /// The imposed print sheets (view only).
    Sheets,
}

/// A message for the user (shown over the canvas).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub error: bool,
    pub text: String,
}

/// Image file extensions the pool imports.
pub const IMAGE_EXTENSIONS: [&str; 5] = ["tif", "tiff", "png", "jpg", "jpeg"];

/// The shell model of one window.
pub struct Controller {
    pub session: ZineSession,
    pub project_path: Option<PathBuf>,
    /// The project as last opened, created or saved.
    saved_project: ZineProject,
    pub settings: SharedSettings,
    generation: u64,

    pub mode: CanvasMode,
    pub active_spread: usize,
    /// Half of the spread the page layouts apply to.
    pub active_side: PageSide,
    pub active_sheet: usize,
    pub sheet_side: SheetSide,
    pub selected_pool_asset: Option<AssetId>,
    /// Selected image frame on the active spread.
    pub selected_slot: Option<SlotId>,
    /// Text frame edited on the active spread.
    pub editing_text: Option<SlotId>,
    pub show_guides: bool,
    pub show_grid: bool,
    pub show_rulers: bool,
    pub pool_unused_only: bool,
    /// Format style chosen in the layout dock.
    pub selected_style: Option<TextStyleId>,

    pub(crate) drag: Option<CanvasDrag>,
    pub(crate) text: TextState,
    /// Undo group of a slider or frame drag (`BeginGesture` … `EndGesture`).
    gesture: Option<u64>,
    gesture_seq: u64,
    notices: Vec<Notice>,
    /// Result of the last print pass: text, failed.
    pub print_status: Option<(String, bool)>,
    /// Result of the last calibration print or export.
    pub calibration_status: Option<(String, bool)>,
    /// The duplex calibration dialog calibrates the cover paper.
    pub calibration_cover: bool,
}

impl Controller {
    /// A controller with the user's settings (`persist`: read from and written to the settings
    /// file shared with the egui shell) and the installed printers.
    #[must_use]
    pub fn new(persist: bool) -> Self {
        let path = persist.then(SharedSettings::default_path).flatten();
        let mut ctrl = Self::with_settings(SharedSettings::load(path));
        ctrl.session.refresh_printers();
        ctrl.mark_saved();
        ctrl
    }

    /// A controller with `settings` and no printers (tests).
    #[must_use]
    pub fn with_settings(settings: SharedSettings) -> Self {
        let mut session = ZineSession::new(starter_project(settings.default_image_fit));
        session.duplex_offsets = settings.duplex_offsets.clone();
        let saved_project = session.project.clone();
        Self {
            session,
            project_path: None,
            saved_project,
            settings,
            generation: 1,
            mode: CanvasMode::Spread,
            active_spread: 0,
            active_side: PageSide::Right,
            active_sheet: 0,
            sheet_side: SheetSide::Front,
            selected_pool_asset: None,
            selected_slot: None,
            editing_text: None,
            show_guides: true,
            show_grid: false,
            show_rulers: true,
            pool_unused_only: false,
            selected_style: None,
            drag: None,
            text: TextState::default(),
            gesture: None,
            gesture_seq: 0,
            notices: Vec::new(),
            print_status: None,
            calibration_status: None,
            calibration_cover: false,
        }
    }

    // ------------------------------------------------------------------ generation, notices

    /// Counter that moves with every change of the model.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Marks the model as changed.
    pub fn touch(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.notices.push(Notice {
            error: false,
            text: text.into(),
        });
        self.touch();
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.notices.push(Notice {
            error: true,
            text: text.into(),
        });
        self.touch();
    }

    /// The notices since the last call.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    /// Saves the shared settings (when persistent).
    pub fn save_settings(&mut self) {
        self.settings.save();
    }

    // ------------------------------------------------------------------ commands, undo

    /// Runs a document command; an error becomes a notice. Returns whether it succeeded.
    pub fn exec(&mut self, cmd: ZineCommand) -> bool {
        let typing = matches!(cmd, ZineCommand::UpdateTextSlot { .. }) && self.text.typing;
        if !typing {
            self.text.typing = false;
        }
        let group = self.gesture.or(typing.then_some(self.text.typing_gesture));
        self.session.set_undo_gesture(group);
        let ok = match self.session.execute(cmd) {
            Ok(()) => true,
            Err(e) => {
                self.error(e.to_string());
                false
            }
        };
        // The group stays open until a command outside it (the session ends a group when the
        // id changes).
        self.clamp_indices();
        self.touch();
        ok
    }

    /// A new undo group id (frame drags, sliders, typing).
    pub(crate) fn next_gesture_id(&mut self) -> u64 {
        self.gesture_seq = self.gesture_seq.wrapping_add(1);
        self.gesture_seq
    }

    /// Starts grouping the following changes into one undo step.
    pub fn begin_gesture(&mut self) {
        let id = self.next_gesture_id();
        self.gesture = Some(id);
    }

    pub fn end_gesture(&mut self) {
        self.gesture = None;
    }

    pub fn undo(&mut self) -> bool {
        self.text.typing = false;
        let ok = self.session.undo();
        if ok {
            self.after_history_step();
        }
        ok
    }

    pub fn redo(&mut self) -> bool {
        self.text.typing = false;
        let ok = self.session.redo();
        if ok {
            self.after_history_step();
        }
        ok
    }

    fn after_history_step(&mut self) {
        self.clamp_indices();
        if self
            .editing_text
            .is_some_and(|id| self.text_slot(id).is_none())
        {
            self.editing_text = None;
        }
        if self
            .selected_slot
            .is_some_and(|id| self.image_slot(id).is_none())
        {
            self.selected_slot = None;
        }
        let text = self.editing_text_slot().map(|s| s.text.clone());
        self.text.clamp(text.as_deref());
        self.touch();
    }

    /// Keeps the active spread and sheet inside the zine.
    pub fn clamp_indices(&mut self) {
        let max_spread = self.session.project.spreads.len().saturating_sub(1);
        if self.active_spread > max_spread {
            self.active_spread = max_spread;
            self.selected_slot = None;
            self.editing_text = None;
        }
        let max_sheet = (self.session.project.page_count / 4).saturating_sub(1);
        if self.active_sheet > max_sheet {
            self.active_sheet = max_sheet;
        }
    }

    // ------------------------------------------------------------------ files

    /// Whether the project has changes that are not saved.
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.session.project != self.saved_project
    }

    /// The current project counts as saved.
    pub fn mark_saved(&mut self) {
        self.saved_project = self.session.project.clone();
        self.touch();
    }

    /// The display colour space is a property of the screen, not a change of the project.
    pub(crate) fn keep_saved_display_space(&mut self, space: lumaprint_cms::WorkingColorSpace) {
        self.saved_project.print_setup.display_space = space;
    }

    /// Window title: project name and a `*` for unsaved changes.
    #[must_use]
    pub fn title(&self) -> String {
        let name = self.project_name();
        format!(
            "{}{name} – LumaZine",
            if self.is_modified() { "* " } else { "" }
        )
    }

    /// File name of the project, or *New zine*.
    #[must_use]
    pub fn project_name(&self) -> String {
        self.project_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(
                || tr!("New zine").to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
    }

    fn reset_view(&mut self) {
        self.active_spread = 0;
        self.active_sheet = 0;
        self.active_side = PageSide::Right;
        self.selected_slot = None;
        self.editing_text = None;
        self.selected_pool_asset = None;
        self.selected_style = None;
        self.drag = None;
        self.text = TextState::default();
        self.print_status = None;
    }

    /// Starts a new zine.
    pub fn new_project(&mut self) {
        let printers = std::mem::take(&mut self.session.printers);
        self.session = ZineSession::new(starter_project(self.settings.default_image_fit));
        self.session.printers = printers;
        self.session.adopt_default_printer();
        self.session.duplex_offsets = self.settings.duplex_offsets.clone();
        self.project_path = None;
        self.reset_view();
        self.mark_saved();
    }

    /// Opens a `.lumazine` project. Returns whether it opened.
    pub fn open(&mut self, path: &Path) -> bool {
        match ZineSession::open_file(path) {
            Ok(mut session) => {
                session.printers = std::mem::take(&mut self.session.printers);
                session.adopt_default_printer();
                session.duplex_offsets = self.settings.duplex_offsets.clone();
                session.project.default_image_fit = self.settings.default_image_fit;
                session.project.print_setup.display_space =
                    self.session.project.print_setup.display_space;
                self.session = session;
                self.project_path = Some(path.to_path_buf());
                self.reset_view();
                self.mark_saved();
                self.settings.remember_project(path);
                self.save_settings();
                true
            }
            Err(e) => {
                self.error(tr!(
                    "Could not open {file}: {error}",
                    file = path.display(),
                    error = e
                ));
                false
            }
        }
    }

    /// Saves the project to `path`, or to its file. Returns whether it was saved.
    pub fn save(&mut self, path: Option<&Path>) -> bool {
        let Some(path) = path
            .map(Path::to_path_buf)
            .or_else(|| self.project_path.clone())
        else {
            return false;
        };
        match self.session.save_file(&path) {
            Ok(()) => {
                self.project_path = Some(path.clone());
                self.mark_saved();
                self.settings.remember_project(&path);
                self.save_settings();
                self.info(tr!(
                    "Saved {file}",
                    file = path.file_name().unwrap_or_default().to_string_lossy()
                ));
                true
            }
            Err(e) => {
                self.error(tr!("Could not save: {error}", error = e));
                false
            }
        }
    }

    pub fn clear_recent_projects(&mut self) {
        self.settings.recent_projects.clear();
        self.save_settings();
        self.touch();
    }

    /// Image files among `paths`; folders contribute the images directly inside them.
    #[must_use]
    pub fn image_files(paths: &[PathBuf]) -> Vec<PathBuf> {
        let is_image = |p: &Path| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        };
        let mut out = Vec::new();
        for path in paths {
            if path.is_dir() {
                let mut inside: Vec<PathBuf> = std::fs::read_dir(path)
                    .map(|d| {
                        d.flatten()
                            .map(|e| e.path())
                            .filter(|p| is_image(p))
                            .collect()
                    })
                    .unwrap_or_default();
                inside.sort();
                out.extend(inside);
            } else if is_image(path) {
                out.push(path.clone());
            }
        }
        out
    }

    /// Adds photos to the pool; reports how many came in and which failed. Returns the new ids.
    pub fn import_photos(&mut self, paths: &[PathBuf]) -> Vec<AssetId> {
        let mut ids = Vec::new();
        for f in Self::image_files(paths) {
            match self.session.import_photo(&f) {
                Ok(id) => ids.push(id),
                Err(e) => self.error(tr!(
                    "Could not import {file}: {error}",
                    file = f.file_name().unwrap_or_default().to_string_lossy(),
                    error = e
                )),
            }
        }
        if !ids.is_empty() {
            self.info(tr!("{count} image(s) imported.", count = ids.len()));
        }
        self.touch();
        ids
    }

    /// Exports all sheet sides as PNG files into `dir`.
    pub fn export_sheets(&mut self, dir: &Path) -> bool {
        match self.session.render_all_sheets_to_dir(dir, 360) {
            Ok(files) => {
                self.info(tr!(
                    "{count} sheet(s) exported to {dir}.",
                    count = files.len(),
                    dir = dir.display()
                ));
                true
            }
            Err(e) => {
                self.error(tr!("Export error: {error}", error = e));
                false
            }
        }
    }

    // ------------------------------------------------------------------ view state

    /// Shows spread `index` in the editor.
    pub fn select_spread(&mut self, index: usize) {
        self.active_spread = index.min(self.session.project.spreads.len().saturating_sub(1));
        self.mode = CanvasMode::Spread;
        self.selected_slot = None;
        self.editing_text = None;
        self.touch();
    }

    /// Moves inner spread `from` to position `to` and shows it there.
    pub fn move_spread(&mut self, from: usize, to: usize) {
        if from != to && self.exec(ZineCommand::MoveSpread { from, to }) {
            self.select_spread(to);
        }
    }

    pub fn set_mode(&mut self, mode: CanvasMode) {
        self.mode = mode;
        if mode == CanvasMode::Sheets {
            self.editing_text = None;
        }
        self.touch();
    }

    /// Shows a side of a print sheet.
    pub fn select_sheet(&mut self, sheet: usize, side: SheetSide) {
        self.active_sheet = sheet;
        self.sheet_side = side;
        self.mode = CanvasMode::Sheets;
        self.clamp_indices();
        self.touch();
    }

    pub fn set_default_fit(&mut self, fit: ImageFit) {
        self.settings.default_image_fit = fit;
        self.session.project.default_image_fit = fit;
        self.save_settings();
        self.touch();
    }

    /// *View → Workspace background*.
    pub fn set_canvas_backdrop(&mut self, tone: lumaprint_doc::CanvasBackdropTone) {
        self.settings.canvas_backdrop = tone;
        self.save_settings();
        self.touch();
    }

    pub fn set_grid_style(&mut self, style: GridViewStyle) {
        self.settings.grid_view_style = style;
        self.save_settings();
        self.touch();
    }

    /// Selects image frame `slot` (or nothing) and ends text editing.
    pub fn select_slot(&mut self, slot: Option<SlotId>) {
        self.selected_slot = slot;
        self.editing_text = None;
        self.touch();
    }

    /// Starts editing text frame `slot` (caret at the end of its text).
    pub fn edit_text(&mut self, slot: SlotId) {
        self.selected_slot = None;
        self.editing_text = Some(slot);
        let len = self.text_slot(slot).map_or(0, |s| s.text.len());
        self.text.start(slot, len);
        self.touch();
    }

    pub fn clear_selection(&mut self) {
        self.selected_slot = None;
        self.editing_text = None;
        self.touch();
    }

    // ------------------------------------------------------------------ slots

    /// Image frame `id` of the active spread.
    #[must_use]
    pub fn image_slot(&self, id: SlotId) -> Option<&ImageSlot> {
        self.session
            .project
            .spreads
            .get(self.active_spread)
            .and_then(|s| s.find_image_slot(id))
    }

    /// Text frame `id` of the active spread.
    #[must_use]
    pub fn text_slot(&self, id: SlotId) -> Option<&TextSlot> {
        self.session
            .project
            .spreads
            .get(self.active_spread)
            .and_then(|s| s.find_text_slot(id))
    }

    /// The text frame being edited.
    #[must_use]
    pub fn editing_text_slot(&self) -> Option<&TextSlot> {
        self.editing_text.and_then(|id| self.text_slot(id))
    }

    /// The selected image frame when it holds a photo.
    #[must_use]
    pub fn selected_photo_slot(&self) -> Option<ImageSlot> {
        self.selected_slot
            .and_then(|id| self.image_slot(id))
            .filter(|s| s.asset_id.is_some())
            .cloned()
    }

    #[must_use]
    pub fn is_empty_image_slot(&self, id: SlotId) -> bool {
        self.image_slot(id).is_some_and(|s| s.asset_id.is_none())
    }

    /// Shows the photo of `slot` on spread `spread` with a new fit, section, rotation or flip.
    pub fn set_slot_view(
        &mut self,
        spread: usize,
        slot: &ImageSlot,
        change: impl FnOnce(&mut ImageSlot),
    ) -> bool {
        let mut v = slot.clone();
        change(&mut v);
        self.exec(ZineCommand::UpdateSlotCrop {
            spread_index: spread,
            slot_id: slot.id,
            fit: v.fit,
            pan_x: v.pan_x,
            pan_y: v.pan_y,
            zoom: v.zoom,
            rotation_quarter_turns: v.rotation_quarter_turns,
            flip_horizontal: v.flip_horizontal,
            flip_vertical: v.flip_vertical,
        })
    }

    /// *Edit → Delete selection*: first the photo of the selected frame, then the empty frame.
    pub fn delete_selection(&mut self) {
        let Some(slot_id) = self.selected_slot else {
            return;
        };
        if self.is_empty_image_slot(slot_id) {
            self.exec(ZineCommand::RemoveSlot {
                spread_index: self.active_spread,
                slot_id,
            });
            self.selected_slot = None;
        } else {
            self.exec(ZineCommand::AssignPhoto {
                spread_index: self.active_spread,
                slot_id,
                asset_id: None,
            });
        }
    }

    /// Deletes frame `slot_id` of the active spread.
    pub fn delete_frame(&mut self, slot_id: SlotId) {
        self.exec(ZineCommand::RemoveSlot {
            spread_index: self.active_spread,
            slot_id,
        });
        if self.selected_slot == Some(slot_id) {
            self.selected_slot = None;
        }
        if self.editing_text == Some(slot_id) {
            self.editing_text = None;
        }
    }

    /// Makes the empty image frame `slot_id` a text frame holding `text` and edits it.
    pub fn turn_into_text_frame(&mut self, slot_id: SlotId, text: String) {
        self.exec(ZineCommand::ConvertImageSlotToText {
            spread_index: self.active_spread,
            slot_id,
            text,
        });
        if self.text_slot(slot_id).is_some() {
            self.edit_text(slot_id);
        }
    }

    /// Makes the empty text frame `slot_id` an image frame again.
    pub fn turn_into_image_frame(&mut self, slot_id: SlotId) {
        if self.editing_text == Some(slot_id) {
            self.editing_text = None;
        }
        self.exec(ZineCommand::ConvertTextSlotToImage {
            spread_index: self.active_spread,
            slot_id,
        });
    }

    /// Shows or hides the text of frame `slot_id` in print.
    pub fn toggle_text_visible(&mut self, slot_id: SlotId) {
        if let Some(slot) = self.text_slot(slot_id).cloned() {
            self.exec(ZineCommand::UpdateTextSlot {
                spread_index: self.active_spread,
                slot_id,
                text: slot.text,
                visible: !slot.visible,
            });
        }
    }

    /// Puts pool photo `asset_id` on spread `spread_index`: into the selected frame on the
    /// active spread, else the first empty frame (else the first frame).
    pub fn place_pool_asset_on_spread(&mut self, spread_index: usize, asset_id: AssetId) {
        let first_free = |ctrl: &Self| {
            ctrl.session
                .project
                .spreads
                .get(spread_index)
                .and_then(|s| {
                    s.image_slots
                        .iter()
                        .find(|sl| sl.asset_id.is_none())
                        .or_else(|| s.image_slots.first())
                        .map(|sl| sl.id)
                })
        };
        let target = if spread_index == self.active_spread {
            self.selected_slot.or_else(|| first_free(self))
        } else {
            first_free(self)
        };
        if let Some(slot_id) = target
            && self.exec(ZineCommand::AssignPhoto {
                spread_index,
                slot_id,
                asset_id: Some(asset_id),
            })
        {
            self.active_spread = spread_index;
            self.mode = CanvasMode::Spread;
            self.editing_text = None;
            self.selected_slot = Some(slot_id);
            self.touch();
        }
    }

    /// Rotates or flips the photo `asset_id` in every frame that shows it.
    pub fn transform_asset(
        &mut self,
        asset_id: AssetId,
        quarter_turns: u8,
        flip_h: bool,
        flip_v: bool,
    ) {
        let targets: Vec<(usize, ImageSlot)> = self
            .session
            .project
            .spreads
            .iter()
            .enumerate()
            .flat_map(|(si, sp)| {
                sp.image_slots
                    .iter()
                    .filter(|s| s.asset_id == Some(asset_id))
                    .cloned()
                    .map(move |s| (si, s))
            })
            .collect();
        self.begin_gesture();
        for (si, s) in targets {
            self.set_slot_view(si, &s, |v| {
                v.rotation_quarter_turns = (v.rotation_quarter_turns + quarter_turns) % 4;
                v.flip_horizontal ^= flip_h;
                v.flip_vertical ^= flip_v;
            });
        }
        self.end_gesture();
    }

    /// Removes photo `asset_id` from the pool (and from its frames).
    pub fn remove_asset(&mut self, asset_id: AssetId) {
        self.exec(ZineCommand::RemovePhotoFromPool(asset_id));
        if self.selected_pool_asset == Some(asset_id) {
            self.selected_pool_asset = None;
        }
    }

    // ------------------------------------------------------------------ drag and drop

    /// Completes a drag of `payload` dropped on `target` (see [`DropTarget`]).
    pub fn drop_payload(&mut self, payload: DragPayload, target: DropTarget) {
        match (payload, target) {
            (DragPayload::PoolImage(asset_id), DropTarget::Frame { spread, slot }) => {
                if self.exec(ZineCommand::AssignPhoto {
                    spread_index: spread,
                    slot_id: slot,
                    asset_id: Some(asset_id),
                }) && spread == self.active_spread
                {
                    self.selected_slot = Some(slot);
                    self.editing_text = None;
                }
            }
            (DragPayload::PoolImage(asset_id), DropTarget::Spread(spread)) => {
                self.place_pool_asset_on_spread(spread, asset_id);
            }
            (
                DragPayload::SlotImage { spread, slot },
                DropTarget::Frame {
                    spread: s2,
                    slot: t2,
                },
            ) => {
                if (spread, slot) != (s2, t2)
                    && self.exec(ZineCommand::SwapSlotPhotos {
                        a_spread: spread,
                        a_slot: slot,
                        b_spread: s2,
                        b_slot: t2,
                    })
                    && s2 == self.active_spread
                {
                    self.selected_slot = Some(t2);
                }
            }
            (DragPayload::SlotImage { spread, slot }, DropTarget::Pool) => {
                self.exec(ZineCommand::AssignPhoto {
                    spread_index: spread,
                    slot_id: slot,
                    asset_id: None,
                });
            }
            _ => {}
        }
    }

    /// Image files dropped onto frame `slot` of spread `spread` (or into the pool): imported,
    /// the first one into the frame.
    pub fn drop_files(&mut self, paths: &[PathBuf], target: Option<(usize, SlotId)>) {
        let ids = self.import_photos(paths);
        if let (Some((spread, slot)), Some(first)) = (target, ids.first()) {
            self.drop_payload(
                DragPayload::PoolImage(*first),
                DropTarget::Frame { spread, slot },
            );
        }
    }
}

/// What is dragged: a pool photo, or the photo of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DragPayload {
    PoolImage(AssetId),
    SlotImage { spread: usize, slot: SlotId },
}

/// Where a drag ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DropTarget {
    /// An image frame (on the canvas or a sheet list card).
    Frame { spread: usize, slot: SlotId },
    /// A sheet list card outside its frames.
    Spread(usize),
    /// The image pool.
    Pool,
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn ctrl() -> Controller {
        Controller::with_settings(SharedSettings::default())
    }

    fn first_image_slot(c: &Controller, spread: usize) -> SlotId {
        c.session.project.spreads[spread].image_slots[0].id
    }

    #[test]
    fn exec_moves_generation_and_marks_modified() {
        let mut c = ctrl();
        let g = c.generation();
        assert!(!c.is_modified());
        assert!(c.exec(ZineCommand::SetTitle("Zine".into())));
        assert!(c.generation() > g);
        assert!(c.is_modified());
        assert!(c.title().starts_with("* "));
        assert!(c.undo());
        assert!(!c.is_modified());
    }

    #[test]
    fn moving_a_spread_shows_it_and_undoes() {
        let mut c = ctrl();
        while c.session.project.spreads.len() < 4 {
            assert!(c.exec(ZineCommand::AddPages4));
        }
        c.session.project.spreads[1].template_id = Some("moved".into());
        c.move_spread(1, 3);
        assert_eq!(c.active_spread, 3);
        assert_eq!(
            c.session.project.spreads[3].template_id.as_deref(),
            Some("moved")
        );
        assert!(c.undo());
        assert_eq!(
            c.session.project.spreads[1].template_id.as_deref(),
            Some("moved")
        );
        // The cover does not move.
        c.take_notices();
        let cover = c.session.project.spreads[0].clone();
        c.move_spread(0, 2);
        assert_eq!(c.session.project.spreads[0], cover);
        assert!(c.take_notices().iter().any(|n| n.error));
    }

    #[test]
    fn failed_commands_become_error_notices() {
        let mut c = ctrl();
        // The starter zine has the minimum of pages: removing more fails.
        while c.session.project.page_count > 4 {
            assert!(c.exec(ZineCommand::RemovePages4));
        }
        c.take_notices();
        assert!(!c.exec(ZineCommand::RemovePages4));
        let notices = c.take_notices();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].error);
        assert!(c.take_notices().is_empty());
    }

    #[test]
    fn delete_selection_removes_photo_then_frame() {
        let mut c = ctrl();
        let id = c.session.project.photo_pool.add_asset(
            PathBuf::from("x.jpg"),
            30,
            20,
            lumaprint_cms::WorkingColorSpace::Srgb,
            String::new(),
        );
        c.select_spread(1);
        let slot = first_image_slot(&c, 1);
        c.select_slot(Some(slot));
        c.drop_payload(
            DragPayload::PoolImage(id),
            DropTarget::Frame { spread: 1, slot },
        );
        assert_eq!(c.image_slot(slot).and_then(|s| s.asset_id), Some(id));
        c.delete_selection();
        assert!(c.is_empty_image_slot(slot));
        c.delete_selection();
        assert!(c.image_slot(slot).is_none());
        assert_eq!(c.selected_slot, None);
    }

    #[test]
    fn photos_swap_and_go_back_to_the_pool() {
        let mut c = ctrl();
        let a = c.session.project.photo_pool.add_asset(
            PathBuf::from("a.jpg"),
            30,
            20,
            lumaprint_cms::WorkingColorSpace::Srgb,
            String::new(),
        );
        c.place_pool_asset_on_spread(1, a);
        let s1 = first_image_slot(&c, 1);
        let s2 = first_image_slot(&c, 2);
        c.drop_payload(
            DragPayload::SlotImage {
                spread: 1,
                slot: s1,
            },
            DropTarget::Frame {
                spread: 2,
                slot: s2,
            },
        );
        assert_eq!(
            c.session.project.spreads[2]
                .find_image_slot(s2)
                .and_then(|s| s.asset_id),
            Some(a)
        );
        c.drop_payload(
            DragPayload::SlotImage {
                spread: 2,
                slot: s2,
            },
            DropTarget::Pool,
        );
        assert!(
            c.session
                .project
                .photo_usage_counts()
                .get(&a)
                .is_none_or(|n| *n == 0)
        );
    }

    #[test]
    fn empty_frames_become_text_frames_and_back() {
        let mut c = ctrl();
        c.select_spread(1);
        let slot = first_image_slot(&c, 1);
        c.turn_into_text_frame(slot, "Hi".into());
        assert_eq!(c.editing_text, Some(slot));
        assert_eq!(c.editing_text_slot().map(|s| s.text.as_str()), Some("Hi"));
        c.exec(ZineCommand::UpdateTextSlot {
            spread_index: 1,
            slot_id: slot,
            text: String::new(),
            visible: true,
        });
        c.turn_into_image_frame(slot);
        assert!(c.is_empty_image_slot(slot));
        assert_eq!(c.editing_text, None);
    }

    #[test]
    fn saving_and_opening_keep_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("z.lumazine");
        let mut c = ctrl();
        c.exec(ZineCommand::SetTitle("Saved".into()));
        assert!(c.save(Some(&path)));
        assert!(!c.is_modified());
        assert_eq!(c.settings.recent_projects.len(), 1);
        c.new_project();
        assert_ne!(c.session.project.title, "Saved");
        assert!(c.open(&path));
        assert_eq!(c.session.project.title, "Saved");
        assert!(!c.open(&dir.path().join("missing.lumazine")));
        assert!(c.take_notices().iter().any(|n| n.error));
    }

    #[test]
    fn image_files_from_folders_and_files() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["b.JPG", "a.png", "notes.txt"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        let files = Controller::image_files(&[dir.path().to_path_buf()]);
        let names: Vec<_> = files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["a.png", "b.JPG"]);
    }
}
