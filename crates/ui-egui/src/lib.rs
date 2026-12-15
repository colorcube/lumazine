//! L6 Fine-Art Desktop UI (`egui` / `eframe`) for **LumaZine**, closely aligned with
//! **LumaPrint**'s studio shell: menu bar, global toolbar, image pool with drag-and-drop,
//! page/spread list with live miniature previews, distinct image/text slot frames with
//! direct on-page text editing, canvas-only Ctrl+Wheel zoom, and all 13 calibrated themes.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unimplemented,
        clippy::todo,
        clippy::unreachable
    )
)]

pub mod i18n;
pub use lumaprint_ui_kit::theme;

use egui::{
    Align2, Color32, ColorImage, Context, CornerRadius, FontId, Key, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};
use i18n::UiLang;
use lumaprint_cms::{IccProfile, RenderingIntent, ViewingLight};
use lumaprint_color::ImageBuffer16;
use lumaprint_geom::{
    DisplayUnit, RectMm, SizeMm, frame_pan_after_drag, frame_zoom_after_wheel,
    place_image_in_frame, pt_to_mm,
};
pub use lumaprint_ui_kit::{
    KdeTypography, ThemeKind, Tokens, apply_theme_and_typography, install_kde_system_fonts,
};
use lumaprint_ui_kit::{
    ResizeHandle, SELECTION_COLOR, SELECTION_HANDLE_FILL, add_length_drag, add_length_slider,
    build_thumbnail_color_image, draw_resize_handles, draw_selection_frame, fmt_mm,
    hit_test_resize_handles, locale_slider, sync_wayland_display_space,
};
use lumazine_doc::{
    AssetId, BleedEdges, DuplexFlip, GridRect, GutterRule, ImageFit, ImageSlot, MarkMode,
    PaperProfile, SlotId, TextAlign, TextSlotRole, ZineGeometry, ZineProject,
};
use lumazine_engine::{ZineCommand, ZineSession};
use lumazine_grid::{
    BuiltinTemplate, PageSide, is_gutter_crossing_allowed, project_grid_rect_mm,
    snap_point_mm_to_grid_cell, solve_spread_layout,
};
use lumazine_impose::{
    PrintPassKind, SheetSide, build_print_passes, impose_saddle_stitch, solve_sheet_side,
};
use lumazine_render::render_sheet_side_16bit;
use std::collections::HashMap;
use std::path::PathBuf;

/// LumaZine edits lengths in millimetres only (no unit setting yet).
const MM: DisplayUnit = DisplayUnit::Mm;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasMode {
    #[default]
    SpreadEditor,
    ImposedSheetPreview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DockEdge {
    #[default]
    Left,
    Bottom,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LeftDockTab {
    #[default]
    Pool,
    Pages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Format,
    Layout,
    Output,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragPayload {
    PoolImage(AssetId),
    SlotImage {
        spread_index: usize,
        slot_id: SlotId,
        asset_id: AssetId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum GridDragOp {
    Resize {
        slot_id: SlotId,
        is_text: bool,
        orig: GridRect,
        handle: ResizeHandle,
        preview: GridRect,
    },
    Move {
        slot_id: SlotId,
        is_text: bool,
        orig: GridRect,
        orig_rect_mm: lumaprint_geom::RectMm,
        grab_mm: (f64, f64),
        preview: GridRect,
    },
    CreateImage {
        anchor_cell: (u8, u8),
        preview: GridRect,
    },
}

/// Distinct visual color for text slot frames (clearly separated from blue image slot frames).
const TEXT_FRAME_COLOR: Color32 = Color32::from_rgb(195, 130, 255);
const PLACED_GREEN: Color32 = Color32::from_rgb(70, 190, 120);

/// Visual rendering style for the 12×12 layout grid overlay on the spread canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum GridViewStyle {
    /// Stroked individual grid module blocks.
    #[default]
    Blocks,
    /// Full-span dashed guide lines across each page (Scribus / InDesign style).
    DashedLines,
}

/// Persisted user preferences stored in `$XDG_CONFIG_HOME/lumazine/settings.json`
/// (fallback `$HOME/.config/lumazine/settings.json`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct UserSettings {
    #[serde(default)]
    default_image_fit: ImageFit,
    #[serde(default)]
    grid_view_style: GridViewStyle,
    #[serde(default)]
    theme_label: Option<String>,
    #[serde(default = "default_ui_scale")]
    ui_scale: f32,
    #[serde(default)]
    lang: Option<String>,
}

fn default_ui_scale() -> f32 {
    1.0
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            default_image_fit: ImageFit::Fit,
            grid_view_style: GridViewStyle::Blocks,
            theme_label: None,
            ui_scale: 1.0,
            lang: None,
        }
    }
}

impl UserSettings {
    fn config_path() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return Some(
                    PathBuf::from(trimmed)
                        .join("lumazine")
                        .join("settings.json"),
                );
            }
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .map(|h| {
                PathBuf::from(h)
                    .join(".config")
                    .join("lumazine")
                    .join("settings.json")
            })
    }

    fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// Main desktop application state for **LumaZine**.
pub struct LumaZineApp {
    pub session: ZineSession,
    pub project_path: Option<PathBuf>,
    pub lang: UiLang,
    pub lang_override: Option<UiLang>,
    pub theme_kind: ThemeKind,
    pub tokens: Tokens,
    pub kde_typography: KdeTypography,
    pub ui_scale: f32,
    pub default_image_fit: ImageFit,
    pub grid_view_style: GridViewStyle,
    pub canvas_mode: CanvasMode,
    pub settings_tab: SettingsTab,
    pub zoom: f32,

    // Dock layout & collapsibility (matching LumaPrint)
    pub pool_position: DockEdge,
    pub page_list_position: DockEdge,
    pub left_dock_collapsed: bool,
    pub right_dock_collapsed: bool,
    pub bottom_dock_collapsed: bool,
    pub active_left_tab: LeftDockTab,
    pub active_bottom_tab: LeftDockTab,

    // Canvas & Editor state
    pub active_spread: usize,
    pub active_page_side: PageSide,
    pub selected_pool_asset: Option<AssetId>,
    pub selected_image_slot: Option<SlotId>,
    pub editing_text_slot: Option<SlotId>,
    pub active_sheet_index: usize,
    pub active_sheet_side: SheetSide,
    pub show_slot_guides: bool,
    pub show_grid_lines: bool,
    pub show_rulers: bool,
    pub pool_unused_only: bool,
    pub show_about_modal: bool,
    pub status_message: String,

    // Internal Drag & Drop + Interactive Grid Resize/Move/Create state
    active_drag: Option<DragPayload>,
    grid_drag: Option<GridDragOp>,
    last_drag_pos: Option<Pos2>,
    last_pool_rect: Rect,
    last_canvas_slot_rects: Vec<(SlotId, Rect)>,
    last_page_card_rects: Vec<(usize, Rect)>,

    // Cached preview textures
    preview_texture: Option<TextureHandle>,
    preview_dirty: bool,
    thumb_textures: HashMap<AssetId, TextureHandle>,
    spread_thumb_textures: HashMap<usize, TextureHandle>,
    spread_thumbs_dirty: bool,
    last_applied_theme: Option<(ThemeKind, u32)>,
}

impl Default for LumaZineApp {
    fn default() -> Self {
        Self::new()
    }
}

impl LumaZineApp {
    /// Initializes process-wide language from the user environment before the first frame.
    pub fn init_language() -> UiLang {
        let lang = UiLang::from_env();
        lang.apply_global();
        lang
    }

    /// Installs KDE system fonts & applies the default `ProMedium` theme on startup.
    pub fn init_kde_theme(ctx: &Context) -> KdeTypography {
        ctx.options_mut(|opt| opt.zoom_with_keyboard = false);
        let typo = install_kde_system_fonts(ctx);
        apply_theme_and_typography(ctx, ThemeKind::default(), &typo, 1.0);
        typo
    }

    /// Creates a new LumaZine studio app initialized with a default 12-page `140 × 140 mm` square zine on A4 landscape.
    pub fn new() -> Self {
        let saved = UserSettings::load();
        let lang_override = match saved.lang.as_deref() {
            Some("de") => Some(UiLang::De),
            Some("en") => Some(UiLang::En),
            _ => None,
        };
        let lang = if let Some(l) = lang_override {
            l.apply_global();
            l
        } else {
            Self::init_language()
        };
        let default_image_fit = saved.default_image_fit;
        let grid_view_style = saved.grid_view_style;
        let mut project = build_starter_project();
        project.default_image_fit = default_image_fit;
        for spread in &mut project.spreads {
            for slot in &mut spread.image_slots {
                if slot.asset_id.is_none() {
                    slot.fit = default_image_fit;
                }
            }
        }
        let mut session = ZineSession::new(project);
        session.refresh_printers();
        let theme_kind = saved
            .theme_label
            .as_deref()
            .and_then(|lbl| ThemeKind::ALL.iter().copied().find(|tk| tk.label() == lbl))
            .unwrap_or_default();
        let ui_scale = saved.ui_scale.clamp(0.85, 1.35);
        let tokens = Tokens::for_kind(theme_kind);

        Self {
            session,
            project_path: None,
            lang,
            lang_override,
            theme_kind,
            tokens,
            kde_typography: KdeTypography::default(),
            ui_scale,
            default_image_fit,
            grid_view_style,
            canvas_mode: CanvasMode::SpreadEditor,
            settings_tab: SettingsTab::Format,
            zoom: 1.0,
            pool_position: DockEdge::Left,
            page_list_position: DockEdge::Bottom,
            left_dock_collapsed: false,
            right_dock_collapsed: false,
            bottom_dock_collapsed: false,
            active_left_tab: LeftDockTab::Pool,
            active_bottom_tab: LeftDockTab::Pages,
            active_spread: 0,
            active_page_side: PageSide::Right,
            selected_pool_asset: None,
            selected_image_slot: None,
            editing_text_slot: None,
            active_sheet_index: 0,
            active_sheet_side: SheetSide::Front,
            show_slot_guides: true,
            show_grid_lines: false,
            show_rulers: true,
            pool_unused_only: false,
            show_about_modal: false,
            status_message: String::new(),
            active_drag: None,
            grid_drag: None,
            last_drag_pos: None,
            last_pool_rect: Rect::NOTHING,
            last_canvas_slot_rects: Vec::new(),
            last_page_card_rects: Vec::new(),
            preview_texture: None,
            preview_dirty: true,
            thumb_textures: HashMap::new(),
            spread_thumb_textures: HashMap::new(),
            spread_thumbs_dirty: true,
            last_applied_theme: None,
        }
    }

    fn save_user_settings(&self) {
        let settings = UserSettings {
            default_image_fit: self.default_image_fit,
            grid_view_style: self.grid_view_style,
            theme_label: Some(self.theme_kind.label().to_string()),
            ui_scale: self.ui_scale,
            lang: self.lang_override.map(|l| match l {
                UiLang::De => "de".to_string(),
                UiLang::En => "en".to_string(),
            }),
        };
        settings.save();
    }

    /// Opens an existing `.lumazine` project file into the app.
    pub fn open_project_file(&mut self, path: PathBuf) {
        match ZineSession::open_file(&path) {
            Ok(mut session) => {
                session.refresh_printers();
                session.project.default_image_fit = self.default_image_fit;
                self.session = session;
                self.project_path = Some(path.clone());
                self.active_spread = 0;
                self.active_sheet_index = 0;
                self.editing_text_slot = None;
                self.selected_image_slot = None;
                self.thumb_textures.clear();
                self.spread_thumb_textures.clear();
                self.preview_dirty = true;
                self.spread_thumbs_dirty = true;
                self.status_message = format!("Loaded {}", path.display());
            }
            Err(e) => {
                self.status_message = format!("Error: {e}");
            }
        }
    }

    /// Follows the monitor's color space (Wayland `wp_color_manager_v1`, `Auto`) and
    /// re-renders previews and thumbnails when it changes.
    fn sync_display_color_space(&mut self) {
        let resolved = sync_wayland_display_space(None);
        let setup = &mut self.session.project.print_setup;
        if setup.display_space != resolved {
            setup.display_space = resolved;
            self.thumb_textures.clear();
            self.mark_all_previews_dirty();
        }
    }

    /// Whether the photo in `slot` overflows its on-screen frame `frame_px` horizontally /
    /// vertically, i.e. whether panning along that axis has a visible effect.
    fn slot_image_overflows(&self, slot: &ImageSlot, frame_px: Rect) -> (bool, bool) {
        let Some((buf, _)) = slot
            .asset_id
            .and_then(|id| self.session.loaded_images.get(&id))
        else {
            return (false, false);
        };
        let (w, h) = if slot.rotation_quarter_turns % 2 == 1 {
            (buf.height, buf.width)
        } else {
            (buf.width, buf.height)
        };
        let frame = RectMm::new(
            0.0,
            0.0,
            f64::from(frame_px.width()),
            f64::from(frame_px.height()),
        );
        place_image_in_frame(
            frame,
            f64::from(w) / f64::from(h.max(1)),
            slot.fit == ImageFit::Fill,
            f64::from(slot.zoom),
            (f64::from(slot.pan_x), f64::from(slot.pan_y)),
        )
        .overflows()
    }

    fn mark_all_previews_dirty(&mut self) {
        self.preview_dirty = true;
        self.spread_thumbs_dirty = true;
    }

    fn run_cmd(&mut self, cmd: ZineCommand) {
        match self.session.execute(cmd) {
            Ok(()) => {
                self.mark_all_previews_dirty();
                self.clamp_indices();
            }
            Err(e) => {
                self.status_message = format!("Error: {e}");
            }
        }
    }

    fn clamp_indices(&mut self) {
        let max_spread = self.session.project.spreads.len().saturating_sub(1);
        if self.active_spread > max_spread {
            self.active_spread = max_spread;
            self.selected_image_slot = None;
            self.editing_text_slot = None;
        }
        let max_sheet = (self.session.project.page_count / 4).saturating_sub(1);
        if self.active_sheet_index > max_sheet {
            self.active_sheet_index = max_sheet;
        }
    }

    fn action_new_project(&mut self) {
        let mut proj = build_starter_project();
        proj.default_image_fit = self.default_image_fit;
        for spread in &mut proj.spreads {
            for slot in &mut spread.image_slots {
                if slot.asset_id.is_none() {
                    slot.fit = self.default_image_fit;
                }
            }
        }
        self.session = ZineSession::new(proj);
        self.session.refresh_printers();
        self.project_path = None;
        self.active_spread = 0;
        self.active_sheet_index = 0;
        self.editing_text_slot = None;
        self.selected_image_slot = None;
        self.thumb_textures.clear();
        self.spread_thumb_textures.clear();
        self.mark_all_previews_dirty();
        self.status_message = self
            .lang
            .t("Neues Projekt erstellt", "New project created")
            .to_string();
    }

    fn action_open_project_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LumaZine", &["lumazine"])
            .pick_file()
        {
            self.open_project_file(path);
        }
    }

    fn action_save_project(&mut self, save_as: bool) {
        let target = if save_as {
            None
        } else {
            self.project_path.clone()
        }
        .or_else(|| {
            rfd::FileDialog::new()
                .add_filter("LumaZine", &["lumazine"])
                .set_file_name("zine.lumazine")
                .save_file()
        });
        if let Some(path) = target {
            match self.session.save_file(&path) {
                Ok(()) => {
                    self.project_path = Some(path.clone());
                    self.status_message = format!("Saved {}", path.display());
                }
                Err(e) => self.status_message = format!("Save error: {e}"),
            }
        }
    }

    fn action_import_photos_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter("Images", &["tif", "tiff", "png", "jpg", "jpeg"])
            .pick_files()
        {
            for f in files {
                let _ = self.session.import_photo(&f);
            }
            self.mark_all_previews_dirty();
        }
    }

    fn place_pool_asset_on_spread(&mut self, spread_index: usize, asset_id: AssetId) {
        let target_slot = if spread_index == self.active_spread {
            self.selected_image_slot.or_else(|| {
                self.session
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
            })
        } else {
            self.session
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

        if let Some(slot_id) = target_slot {
            self.run_cmd(ZineCommand::AssignPhoto {
                spread_index,
                slot_id,
                asset_id: Some(asset_id),
            });
            self.active_spread = spread_index;
            self.selected_image_slot = Some(slot_id);
        }
    }

    /// Handles keyboard shortcuts AND Ctrl+MouseWheel canvas-only zoom (matching `LumaPrint`:
    /// never scales the GUI!).
    fn handle_keyboard_and_wheel_shortcuts(&mut self, ctx: &Context) {
        // Hard-lock egui's built-in GUI zoom to 1.0 so Ctrl+Wheel / Ctrl++ never scales the UI.
        ctx.options_mut(|opt| opt.zoom_with_keyboard = false);
        if (ctx.zoom_factor() - 1.0).abs() > 0.001 {
            ctx.set_zoom_factor(1.0);
        }

        // Ctrl + Mouse Wheel zooms ONLY the canvas (even if a widget has focus)
        let wheel_zoom_factor: f32 = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let zd = i.zoom_delta();
            if (zd - 1.0).abs() > 0.001 {
                zd
            } else if cmd && i.raw_scroll_delta.y.abs() > 0.1 {
                if i.raw_scroll_delta.y > 0.0 {
                    1.12
                } else {
                    1.0 / 1.12
                }
            } else {
                1.0
            }
        });
        if (wheel_zoom_factor - 1.0).abs() > 0.001 {
            self.zoom = (self.zoom * wheel_zoom_factor).clamp(0.4, 3.0);
        }

        // Escape exits inline on-page text editing
        if self.editing_text_slot.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.editing_text_slot = None;
            return;
        }

        if ctx.wants_keyboard_input() {
            return;
        }

        let mut trigger_undo = false;
        let mut trigger_redo = false;
        let mut trigger_save = false;
        let mut trigger_open = false;
        let mut trigger_new = false;
        let mut zoom_delta: f32 = 0.0;
        let mut zoom_reset = false;
        let mut delete_pressed = false;

        ctx.input(|i| {
            if !i.modifiers.any() {
                if i.key_pressed(Key::Delete) {
                    delete_pressed = true;
                }
                if i.key_pressed(Key::F8) {
                    self.bottom_dock_collapsed = !self.bottom_dock_collapsed;
                }
                if i.key_pressed(Key::F9) {
                    self.left_dock_collapsed = !self.left_dock_collapsed;
                }
                if i.key_pressed(Key::F10) {
                    self.right_dock_collapsed = !self.right_dock_collapsed;
                }
            }

            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let shift = i.modifiers.shift;
            if !cmd {
                return;
            }

            if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                zoom_delta += 0.15;
            }
            if i.key_pressed(Key::Minus) {
                zoom_delta -= 0.15;
            }
            if i.key_pressed(Key::Num0) {
                zoom_reset = true;
            }
            for ev in &i.events {
                if let egui::Event::Text(txt) = ev {
                    if txt == "+" || txt == "=" {
                        zoom_delta = 0.15;
                    } else if txt == "-" {
                        zoom_delta = -0.15;
                    }
                }
            }

            if !shift && i.key_pressed(Key::Z) {
                trigger_undo = true;
            } else if i.key_pressed(Key::Y) || (shift && i.key_pressed(Key::Z)) {
                trigger_redo = true;
            } else if !shift && i.key_pressed(Key::S) {
                trigger_save = true;
            } else if !shift && i.key_pressed(Key::O) {
                trigger_open = true;
            } else if !shift && i.key_pressed(Key::N) {
                trigger_new = true;
            } else if !shift && i.key_pressed(Key::Num1) {
                self.canvas_mode = CanvasMode::SpreadEditor;
                self.preview_dirty = true;
            } else if !shift && i.key_pressed(Key::Num2) {
                self.canvas_mode = CanvasMode::ImposedSheetPreview;
                self.preview_dirty = true;
            } else if !shift && i.key_pressed(Key::G) {
                self.show_slot_guides = !self.show_slot_guides;
            } else if !shift && i.key_pressed(Key::R) {
                self.show_rulers = !self.show_rulers;
            } else if shift && i.key_pressed(Key::S) {
                self.session.project.print_setup.softproof.enabled =
                    !self.session.project.print_setup.softproof.enabled;
                self.mark_all_previews_dirty();
            } else if shift && i.key_pressed(Key::W) {
                self.session
                    .project
                    .print_setup
                    .softproof
                    .simulate_paper_white = !self
                    .session
                    .project
                    .print_setup
                    .softproof
                    .simulate_paper_white;
                self.mark_all_previews_dirty();
            } else if shift && i.key_pressed(Key::G) {
                self.session.project.print_setup.softproof.gamut_warning =
                    !self.session.project.print_setup.softproof.gamut_warning;
                self.mark_all_previews_dirty();
            }
        });

        if zoom_reset {
            self.zoom = 1.0;
        } else if zoom_delta.abs() > 0.001 {
            self.zoom = (self.zoom + zoom_delta).clamp(0.4, 3.0);
        }

        if delete_pressed {
            if let Some(slot_id) = self.selected_image_slot {
                self.run_cmd(ZineCommand::AssignPhoto {
                    spread_index: self.active_spread,
                    slot_id,
                    asset_id: None,
                });
            }
        }
        if trigger_undo && self.session.undo() {
            self.mark_all_previews_dirty();
            self.clamp_indices();
        }
        if trigger_redo && self.session.redo() {
            self.mark_all_previews_dirty();
            self.clamp_indices();
        }
        if trigger_save {
            self.action_save_project(false);
        }
        if trigger_open {
            self.action_open_project_dialog();
        }
        if trigger_new {
            self.action_new_project();
        }
    }

    /// Renders the complete UI for one frame (callable from `eframe::App::update` and headless tests).
    pub fn render_ui(&mut self, ctx: &Context) {
        let scale_key = (self.ui_scale * 100.0).round() as u32;
        if self.last_applied_theme != Some((self.theme_kind, scale_key)) {
            self.tokens = apply_theme_and_typography(
                ctx,
                self.theme_kind,
                &self.kde_typography,
                self.ui_scale,
            );
            self.last_applied_theme = Some((self.theme_kind, scale_key));
        }

        self.sync_display_color_space();
        self.handle_keyboard_and_wheel_shortcuts(ctx);

        // OS drag-and-drop for images & `.lumazine` projects
        let dropped_paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for p in dropped_paths {
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lumazine"))
            {
                self.open_project_file(p);
            } else if let Err(e) = self.session.import_photo(&p) {
                self.status_message = format!("Import error: {e}");
            } else {
                self.mark_all_previews_dirty();
                self.status_message = format!("Imported {}", p.display());
            }
        }

        self.ensure_preview_texture(ctx);
        self.ensure_pool_thumbnails(ctx);
        self.ensure_spread_thumbnails(ctx);

        self.last_canvas_slot_rects.clear();
        self.last_page_card_rects.clear();

        self.draw_top_menu_and_toolbar(ctx);

        let has_left_pool = self.pool_position == DockEdge::Left;
        let has_left_pages = self.page_list_position == DockEdge::Left;
        let has_bottom_pool = self.pool_position == DockEdge::Bottom;
        let has_bottom_pages = self.page_list_position == DockEdge::Bottom;

        if has_left_pool || has_left_pages {
            self.draw_left_dock(ctx, has_left_pool, has_left_pages);
        }
        self.draw_right_settings_panel(ctx);
        if has_bottom_pool || has_bottom_pages {
            self.draw_bottom_dock_panel(ctx, has_bottom_pool, has_bottom_pages);
        }
        self.draw_central_canvas(ctx);

        // Complete internal drag-and-drop & render floating ghost preview
        self.handle_active_drag_overlay_and_drop(ctx);

        if self.show_about_modal {
            self.draw_about_modal(ctx);
        }
    }

    fn handle_active_drag_overlay_and_drop(&mut self, ctx: &Context) {
        let Some(payload) = self.active_drag else {
            return;
        };

        let (pointer_pos, released) = ctx.input(|i| {
            let pos = i.pointer.interact_pos().or(i.pointer.hover_pos());
            let rel = i.pointer.any_released() || !i.pointer.primary_down();
            (pos, rel)
        });
        if let Some(pos) = pointer_pos {
            self.last_drag_pos = Some(pos);
        }

        // Paint floating thumbnail ghost while dragging
        if let Some(pos) = self.last_drag_pos {
            let asset_id = match payload {
                DragPayload::PoolImage(id) => id,
                DragPayload::SlotImage { asset_id, .. } => asset_id,
            };
            let ghost_rect =
                Rect::from_center_size(pos + Vec2::new(14.0, 14.0), Vec2::new(64.0, 48.0));
            let layer = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::new("lumazine_drag_ghost"),
            ));
            layer.rect_filled(
                ghost_rect.expand(2.0),
                CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(20, 20, 20, 200),
            );
            if let Some(tex) = self.thumb_textures.get(&asset_id) {
                layer.image(
                    tex.id(),
                    ghost_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::from_white_alpha(230),
                );
            }
            layer.rect_stroke(
                ghost_rect.expand(2.0),
                CornerRadius::same(4),
                Stroke::new(1.5_f32, self.tokens.accent),
                StrokeKind::Middle,
            );
        }

        if released {
            let drop_pos = self.last_drag_pos;
            self.active_drag = None;
            self.last_drag_pos = None;

            let Some(pos) = drop_pos else {
                return;
            };

            // 1. Dropped onto an image slot on the active canvas?
            if let Some(&(target_slot, _)) = self
                .last_canvas_slot_rects
                .iter()
                .find(|(_, r)| r.contains(pos))
            {
                match payload {
                    DragPayload::PoolImage(asset_id) => {
                        self.run_cmd(ZineCommand::AssignPhoto {
                            spread_index: self.active_spread,
                            slot_id: target_slot,
                            asset_id: Some(asset_id),
                        });
                        self.selected_image_slot = Some(target_slot);
                    }
                    DragPayload::SlotImage {
                        spread_index,
                        slot_id,
                        ..
                    } => {
                        if (spread_index, slot_id) != (self.active_spread, target_slot) {
                            self.run_cmd(ZineCommand::SwapSlotPhotos {
                                a_spread: spread_index,
                                a_slot: slot_id,
                                b_spread: self.active_spread,
                                b_slot: target_slot,
                            });
                            self.selected_image_slot = Some(target_slot);
                        }
                    }
                }
                return;
            }

            // 2. Dropped onto a spread card in the Seitenliste?
            if let Some(&(target_spread, _)) = self
                .last_page_card_rects
                .iter()
                .find(|(_, r)| r.contains(pos))
            {
                if let DragPayload::PoolImage(asset_id) = payload {
                    self.place_pool_asset_on_spread(target_spread, asset_id);
                }
                return;
            }

            // 3. Dropped a placed slot image back over the Bilderpool -> remove from slot
            if let DragPayload::SlotImage {
                spread_index,
                slot_id,
                ..
            } = payload
            {
                if self.last_pool_rect.contains(pos) {
                    self.run_cmd(ZineCommand::AssignPhoto {
                        spread_index,
                        slot_id,
                        asset_id: None,
                    });
                }
            }
        }
    }

    fn ensure_preview_texture(&mut self, ctx: &Context) {
        if !self.preview_dirty && self.preview_texture.is_some() {
            return;
        }
        // Higher preview DPI (150 dpi) keeps photos crisp; in SpreadEditor text is drawn as crisp vector egui text!
        let preview_dpi = 150;
        let rendered = match self.canvas_mode {
            CanvasMode::SpreadEditor => self.session.render_spread_with_options(
                self.active_spread,
                preview_dpi,
                true,
                false, // crisp vector text + inline editing is drawn directly on canvas
            ),
            CanvasMode::ImposedSheetPreview => {
                if let Ok(sheets) = impose_saddle_stitch(self.session.project.page_count) {
                    if let Some(sheet) = sheets.get(self.active_sheet_index) {
                        let pages = match self.active_sheet_side {
                            SheetSide::Front => sheet.front,
                            SheetSide::Back => sheet.back,
                        };
                        match solve_sheet_side(&self.session.project, pages) {
                            Ok(solved) => {
                                let paper = self
                                    .session
                                    .project
                                    .print_setup
                                    .paper_for_sheet(sheet.is_cover_sheet);
                                let icc = paper
                                    .icc_profile_path
                                    .as_ref()
                                    .and_then(|p| IccProfile::from_file(p).ok());
                                render_sheet_side_16bit(
                                    &self.session.project,
                                    &solved,
                                    &self.session.loaded_images,
                                    icc.as_ref(),
                                    preview_dpi,
                                    true,
                                )
                                .map_err(Into::into)
                            }
                            Err(e) => Err(e.into()),
                        }
                    } else {
                        self.session
                            .render_spread(self.active_spread, preview_dpi, true)
                    }
                } else {
                    self.session
                        .render_spread(self.active_spread, preview_dpi, true)
                }
            }
        };

        if let Ok(buf) = rendered {
            let color_img = buffer16_to_color_image(&buf);
            let tex = ctx.load_texture("lumazine_preview", color_img, TextureOptions::LINEAR);
            self.preview_texture = Some(tex);
        }
        self.preview_dirty = false;
    }

    fn ensure_pool_thumbnails(&mut self, ctx: &Context) {
        let missing: Vec<AssetId> = self
            .session
            .project
            .photo_pool
            .assets
            .keys()
            .copied()
            .filter(|id| !self.thumb_textures.contains_key(id))
            .collect();

        for id in missing {
            if let Some((buf, src_space)) = self.session.loaded_images.get(&id) {
                let display = self.session.project.print_setup.display_space;
                let thumb = build_thumbnail_color_image(buf, *src_space, display, 128, 128);
                let tex = ctx.load_texture(
                    format!("pool_thumb_{}", id.0),
                    thumb,
                    TextureOptions::LINEAR,
                );
                self.thumb_textures.insert(id, tex);
            }
        }
    }

    fn ensure_spread_thumbnails(&mut self, ctx: &Context) {
        if !self.spread_thumbs_dirty
            && self.spread_thumb_textures.len() == self.session.project.spreads.len()
        {
            return;
        }
        self.spread_thumb_textures.clear();
        let count = self.session.project.spreads.len();
        for idx in 0..count {
            if let Ok(buf) = self.session.render_spread(idx, 36, true) {
                let color_img = buffer16_to_color_image(&buf);
                let tex = ctx.load_texture(
                    format!("spread_thumb_{idx}"),
                    color_img,
                    TextureOptions::LINEAR,
                );
                self.spread_thumb_textures.insert(idx, tex);
            }
        }
        self.spread_thumbs_dirty = false;
    }

    // -------------------------------------------------------------------------
    // Top Menu Bar & LumaPrint Two-Row Global Toolbar
    // -------------------------------------------------------------------------

    fn draw_top_menu_and_toolbar(&mut self, ctx: &Context) {
        let t = self.tokens;
        let lang = self.lang;
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::new()
                    .fill(t.chrome)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .stroke(Stroke::new(1.0_f32, t.separator)),
            )
            .show(ctx, |ui| {
                // Row A: Main Menu Bar (Datei | Ansicht | Bearbeiten | Einstellungen | Hilfe)
                egui::menu::bar(ui, |ui| {
                    ui.menu_button(lang.t("Datei", "File"), |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui.button(lang.t("Neues Zine  (Ctrl+N)", "New Zine  (Ctrl+N)")).clicked() {
                            self.action_new_project();
                            ui.close_menu();
                        }
                        if ui.button(lang.t("Projekt öffnen…  (Ctrl+O)", "Open Project…  (Ctrl+O)")).clicked() {
                            self.action_open_project_dialog();
                            ui.close_menu();
                        }
                        if ui.button(lang.t("Projekt speichern  (Ctrl+S)", "Save Project  (Ctrl+S)")).clicked() {
                            self.action_save_project(false);
                            ui.close_menu();
                        }
                        if ui.button(lang.t("Speichern unter…", "Save As…")).clicked() {
                            self.action_save_project(true);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button(lang.t("➕ Bilder / Ordner hinzufügen…", "➕ Add images…")).clicked() {
                            self.action_import_photos_dialog();
                            ui.close_menu();
                        }
                        if ui
                            .button(lang.t("🪄 Pool auf Bögen verteilen", "🪄 Distribute pool onto sheets"))
                            .clicked()
                        {
                            self.run_cmd(ZineCommand::AutoDistributePoolImages {
                                only_unassigned: true,
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui
                            .button(lang.t("💾 Alle Bögen als PNG exportieren…", "💾 Export all sheets as PNG…"))
                            .clicked()
                        {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                match self.session.render_all_sheets_to_dir(&dir, 360) {
                                    Ok(files) => {
                                        self.status_message =
                                            format!("Exported {} sheet PNG(s)", files.len());
                                    }
                                    Err(e) => self.status_message = format!("Export error: {e}"),
                                }
                            }
                            ui.close_menu();
                        }
                        if ui
                            .button(lang.t(
                                "🎯 Duplex-Kalibrierungsblatt exportieren…",
                                "🎯 Export duplex calibration sheet…",
                            ))
                            .clicked()
                        {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                match self.session.export_duplex_calibration_sheets(&dir, 360) {
                                    Ok((f, _)) => {
                                        self.status_message =
                                            format!("Calibration saved to {}", f.display());
                                    }
                                    Err(e) => self.status_message = format!("Error: {e}"),
                                }
                            }
                            ui.close_menu();
                        }
                    });

                    ui.menu_button(lang.t("Ansicht", "View"), |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui
                            .radio(
                                self.canvas_mode == CanvasMode::SpreadEditor,
                                lang.t("▢ Doppelseite  (Ctrl+1)", "▢ Spread Editor  (Ctrl+1)"),
                            )
                            .clicked()
                        {
                            self.canvas_mode = CanvasMode::SpreadEditor;
                            self.preview_dirty = true;
                            ui.close_menu();
                        }
                        if ui
                            .radio(
                                self.canvas_mode == CanvasMode::ImposedSheetPreview,
                                lang.t(
                                    "⊞ Druckbogen-Vorschau  (Ctrl+2)",
                                    "⊞ Imposed Print Sheet  (Ctrl+2)",
                                ),
                            )
                            .clicked()
                        {
                            self.canvas_mode = CanvasMode::ImposedSheetPreview;
                            self.preview_dirty = true;
                            ui.close_menu();
                        }

                        ui.separator();
                        let mut show_pool =
                            !self.left_dock_collapsed && self.pool_position != DockEdge::Hidden;
                        if ui
                            .checkbox(&mut show_pool, lang.t("Bilderpool  (F9)", "Image pool  (F9)"))
                            .changed()
                        {
                            if show_pool {
                                if self.pool_position == DockEdge::Hidden {
                                    self.pool_position = DockEdge::Left;
                                }
                                self.left_dock_collapsed = false;
                            } else {
                                self.left_dock_collapsed = true;
                            }
                        }
                        let mut show_right = !self.right_dock_collapsed;
                        if ui
                            .checkbox(
                                &mut show_right,
                                lang.t("Druckeinstellungen  (F10)", "Print settings  (F10)"),
                            )
                            .changed()
                        {
                            self.right_dock_collapsed = !show_right;
                        }
                        let mut show_bottom = !self.bottom_dock_collapsed
                            && self.page_list_position != DockEdge::Hidden;
                        if ui
                            .checkbox(&mut show_bottom, lang.t("Seitenliste  (F8)", "Sheet list  (F8)"))
                            .changed()
                        {
                            if show_bottom {
                                if self.page_list_position == DockEdge::Hidden {
                                    self.page_list_position = DockEdge::Bottom;
                                }
                                self.bottom_dock_collapsed = false;
                            } else {
                                self.bottom_dock_collapsed = true;
                            }
                        }

                        ui.menu_button(lang.t("◫ Docks anordnen", "◫ Arrange docks"), |ui| {
                            self.draw_dock_placement_menu(ui);
                        });

                        ui.separator();
                        ui.checkbox(
                            &mut self.show_slot_guides,
                            lang.t("Slot-Rahmen  (Ctrl+G)", "Slot frames  (Ctrl+G)"),
                        );
                        ui.checkbox(
                            &mut self.show_grid_lines,
                            lang.t("Layout-Raster (12×12)", "Layout grid (12×12)"),
                        );
                        ui.checkbox(
                            &mut self.show_rulers,
                            lang.t("Lineale  (Ctrl+R)", "Rulers  (Ctrl+R)"),
                        );

                        ui.separator();
                        let mut sp = self.session.project.print_setup.softproof;
                        let mut sp_changed = false;
                        if ui
                            .checkbox(
                                &mut sp.enabled,
                                lang.t("👁 Softproof  (Ctrl+Shift+S)", "👁 Soft proof  (Ctrl+Shift+S)"),
                            )
                            .changed()
                        {
                            sp_changed = true;
                        }
                        if ui
                            .add_enabled(
                                sp.enabled,
                                egui::Checkbox::new(
                                    &mut sp.simulate_paper_white,
                                    lang.t(
                                        "Papierweiß simulieren  (Ctrl+Shift+W)",
                                        "Simulate paper white  (Ctrl+Shift+W)",
                                    ),
                                ),
                            )
                            .changed()
                        {
                            sp_changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut sp.gamut_warning,
                                lang.t(
                                    "⚠ Farbumfang-Warnung  (Ctrl+Shift+G)",
                                    "⚠ Gamut warning  (Ctrl+Shift+G)",
                                ),
                            )
                            .changed()
                        {
                            sp_changed = true;
                        }
                        if sp_changed {
                            self.session.project.print_setup.softproof = sp;
                            self.mark_all_previews_dirty();
                        }

                        ui.separator();
                        if ui
                            .button(lang.t("🔍+ Vergrößern  (Ctrl++)", "🔍+ Zoom in  (Ctrl++)"))
                            .clicked()
                        {
                            self.zoom = (self.zoom + 0.15).min(3.0);
                            ui.close_menu();
                        }
                        if ui
                            .button(lang.t("🔍− Verkleinern  (Ctrl+-)", "🔍− Zoom out  (Ctrl+-)"))
                            .clicked()
                        {
                            self.zoom = (self.zoom - 0.15).max(0.4);
                            ui.close_menu();
                        }
                        if ui
                            .button(lang.t("🔍 Zoom zurücksetzen  (Ctrl+0)", "🔍 Reset zoom  (Ctrl+0)"))
                            .clicked()
                        {
                            self.zoom = 1.0;
                            ui.close_menu();
                        }
                    });

                    ui.menu_button(lang.t("Bearbeiten", "Edit"), |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui
                            .add_enabled(
                                self.session.can_undo(),
                                egui::Button::new(lang.t("Rückgängig  (Ctrl+Z)", "Undo  (Ctrl+Z)")),
                            )
                            .clicked()
                        {
                            self.session.undo();
                            self.mark_all_previews_dirty();
                            self.clamp_indices();
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                self.session.can_redo(),
                                egui::Button::new(lang.t("Wiederholen  (Ctrl+Y)", "Redo  (Ctrl+Y)")),
                            )
                            .clicked()
                        {
                            self.session.redo();
                            self.mark_all_previews_dirty();
                            self.clamp_indices();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button(lang.t("+4 Seiten hinzufügen", "Add +4 pages")).clicked() {
                            self.run_cmd(ZineCommand::AddPages4);
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                self.session.project.page_count >= 8,
                                egui::Button::new(lang.t("-4 Seiten entfernen", "Remove -4 pages")),
                            )
                            .clicked()
                        {
                            self.run_cmd(ZineCommand::RemovePages4);
                            ui.close_menu();
                        }
                    });

                    ui.menu_button(lang.t("Einstellungen", "Settings"), |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
                        ui.menu_button(lang.t("Bild-Standard", "Default image fit"), |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
                            if ui
                                .radio(
                                    self.default_image_fit == ImageFit::Fit,
                                    lang.t(
                                        "📐 Bild einpassen (gesamtes Bild sichtbar)",
                                        "📐 Fit image (entire image visible)",
                                    ),
                                )
                                .clicked()
                            {
                                self.default_image_fit = ImageFit::Fit;
                                self.session.project.default_image_fit = ImageFit::Fit;
                                self.save_user_settings();
                                ui.close_menu();
                            }
                            if ui
                                .radio(
                                    self.default_image_fit == ImageFit::Fill,
                                    lang.t(
                                        "⬛ Fläche ausfüllen (Rahmen vollständig füllen)",
                                        "⬛ Fill area (fill slot completely)",
                                    ),
                                )
                                .clicked()
                            {
                                self.default_image_fit = ImageFit::Fill;
                                self.session.project.default_image_fit = ImageFit::Fill;
                                self.save_user_settings();
                                ui.close_menu();
                            }
                        });
                        ui.menu_button(lang.t("Rasteransicht", "Grid view"), |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
                            for (style, lbl) in [
                                (GridViewStyle::Blocks, lang.t("Blöcke", "Blocks")),
                                (
                                    GridViewStyle::DashedLines,
                                    lang.t(
                                        "Linien gestrichelt (Hilfslinien)",
                                        "Dashed lines (guides)",
                                    ),
                                ),
                            ] {
                                if ui.radio(self.grid_view_style == style, lbl).clicked() {
                                    self.grid_view_style = style;
                                    self.save_user_settings();
                                    ui.close_menu();
                                }
                            }
                        });
                        ui.separator();
                        ui.menu_button(lang.t("Erscheinungsbild", "Appearance"), |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
                            ui.label(RichText::new(lang.t("UI-Theme", "UI Theme")).strong());
                            for tk in ThemeKind::ALL {
                                if ui.radio(self.theme_kind == tk, tk.label()).clicked() {
                                    self.theme_kind = tk;
                                    self.save_user_settings();
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            ui.label(
                                RichText::new(format!(
                                    "{} (KDE: {} {:.0} pt)",
                                    lang.t("Schrift & Skalierung", "Font & scaling"),
                                    self.kde_typography.family_name,
                                    self.kde_typography.point_size
                                ))
                                .strong(),
                            );
                            for (scale, lbl) in [
                                (0.90_f32, lang.t("90 % (kompakt)", "90 % (compact)")),
                                (1.00_f32, lang.t("100 % (KDE-Standard)", "100 % (KDE default)")),
                                (1.10_f32, lang.t("110 % (größer)", "110 % (larger)")),
                                (1.25_f32, lang.t("125 % (groß)", "125 % (large)")),
                            ] {
                                if ui.radio((self.ui_scale - scale).abs() < 0.02, lbl).clicked() {
                                    self.ui_scale = scale;
                                    self.save_user_settings();
                                    ui.close_menu();
                                }
                            }
                        });

                        ui.menu_button(lang.t("Sprache", "Language"), |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
                            if ui
                                .radio(
                                    self.lang_override.is_none(),
                                    lang.t("Systemsprache", "System default"),
                                )
                                .clicked()
                            {
                                self.lang_override = None;
                                self.lang = Self::init_language();
                                self.save_user_settings();
                                ui.close_menu();
                            }
                            for l in [UiLang::De, UiLang::En] {
                                if ui.radio(self.lang_override == Some(l), l.label()).clicked() {
                                    self.lang_override = Some(l);
                                    self.lang = l;
                                    l.apply_global();
                                    self.save_user_settings();
                                    ui.close_menu();
                                }
                            }
                        });
                    });

                    ui.menu_button(lang.t("Hilfe", "Help"), |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui.button(lang.t("ℹ Über LumaZine…", "ℹ About LumaZine…")).clicked() {
                            self.show_about_modal = true;
                            ui.close_menu();
                        }
                    });
                });

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                // Row B: LumaPrint-style Global Toolbar
                ui.horizontal_wrapped(|ui| {
                    if draw_undo_redo_button(ui, &t, true, self.session.can_undo())
                        .on_hover_text(lang.t("Rückgängig (Ctrl+Z)", "Undo (Ctrl+Z)"))
                        .clicked()
                    {
                        self.session.undo();
                        self.mark_all_previews_dirty();
                        self.clamp_indices();
                    }
                    if draw_undo_redo_button(ui, &t, false, self.session.can_redo())
                        .on_hover_text(lang.t("Wiederholen (Ctrl+Y)", "Redo (Ctrl+Y)"))
                        .clicked()
                    {
                        self.session.redo();
                        self.mark_all_previews_dirty();
                        self.clamp_indices();
                    }

                    ui.separator();

                    if ui
                        .selectable_label(
                            self.canvas_mode == CanvasMode::SpreadEditor,
                            lang.t("▢ Doppelseite", "▢ Spread"),
                        )
                        .on_hover_text(lang.t("Doppelseiten-Ansicht bearbeiten (Ctrl+1)", "Edit active spread (Ctrl+1)"))
                        .clicked()
                    {
                        self.canvas_mode = CanvasMode::SpreadEditor;
                        self.preview_dirty = true;
                    }
                    if ui
                        .selectable_label(
                            self.canvas_mode == CanvasMode::ImposedSheetPreview,
                            format!(
                                "⊞ {} ({})",
                                lang.t("Druckbögen", "Sheets"),
                                self.session.project.page_count / 4
                            ),
                        )
                        .on_hover_text(lang.t("Ausgeschossene Druckbögen prüfen (Ctrl+2)", "Inspect imposed print sheets (Ctrl+2)"))
                        .clicked()
                    {
                        self.canvas_mode = CanvasMode::ImposedSheetPreview;
                        self.preview_dirty = true;
                    }

                    if draw_slot_guides_toolbar_button(ui, &t, self.show_slot_guides)
                        .on_hover_text(lang.t("Slot-Rahmen anzeigen (gestrichelte Linie) (Ctrl+G)", "Show slot frames (Ctrl+G)"))
                        .clicked()
                    {
                        self.show_slot_guides = !self.show_slot_guides;
                    }
                    if draw_grid_toolbar_button(ui, &t, self.show_grid_lines)
                        .on_hover_text(lang.t(
                            "12×12 Layout-Raster anzeigen (auf freier Fläche ziehen legt neuen Bildrahmen an)",
                            "Show 12×12 layout grid (drag on empty space to draw a new image frame)",
                        ))
                        .clicked()
                    {
                        self.show_grid_lines = !self.show_grid_lines;
                    }
                    if draw_rulers_toolbar_button(ui, &t, self.show_rulers)
                        .on_hover_text(lang.t("Lineale anzeigen (Ctrl+R)", "Show rulers (Ctrl+R)"))
                        .clicked()
                    {
                        self.show_rulers = !self.show_rulers;
                    }

                    ui.separator();

                    // Global Softproof, Paper White, Viewing Light & Gamut Warning (1:1 like LumaPrint)
                    let mut sp = self.session.project.print_setup.softproof;
                    let mut sp_changed = false;
                    if ui
                        .selectable_label(sp.enabled, lang.t("👁 Softproof", "👁 Soft proof"))
                        .on_hover_text(lang.t(
                            "Simuliert das gewählte Papier-ICC-Profil auf dem Monitor (Ctrl+Shift+S)",
                            "Simulates the selected paper ICC profile on screen (Ctrl+Shift+S)",
                        ))
                        .clicked()
                    {
                        sp.enabled = !sp.enabled;
                        sp_changed = true;
                    }
                    if sp.enabled {
                        if ui
                            .checkbox(&mut sp.simulate_paper_white, lang.t("Papierweiß", "Paper white"))
                            .on_hover_text(lang.t("Papierweiß simulieren (Ctrl+Shift+W)", "Simulate paper white (Ctrl+Shift+W)"))
                            .changed()
                        {
                            sp_changed = true;
                        }
                        egui::ComboBox::from_id_salt("viewing_light_combo")
                            .selected_text(sp.viewing_light.label())
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for vl in ViewingLight::ALL {
                                    if ui
                                        .selectable_value(&mut sp.viewing_light, vl, vl.label())
                                        .changed()
                                    {
                                        sp_changed = true;
                                    }
                                }
                            });
                    }
                    if ui
                        .selectable_label(sp.gamut_warning, lang.t("⚠ Farbumfang-Warnung", "⚠ Gamut warning"))
                        .on_hover_text(lang.t(
                            "Markiert nicht druckbare Farben außerhalb des Papier-Farbraums (Ctrl+Shift+G)",
                            "Highlights colors outside the printer gamut (Ctrl+Shift+G)",
                        ))
                        .clicked()
                    {
                        sp.gamut_warning = !sp.gamut_warning;
                        sp_changed = true;
                    }
                    if sp_changed {
                        self.session.project.print_setup.softproof = sp;
                        self.mark_all_previews_dirty();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(format!("{:.0} %", self.zoom * 100.0))
                            .on_hover_text(lang.t("Zoom zurücksetzen (Ctrl+0 / Strg+Mausrad)", "Reset zoom (Ctrl+0 / Ctrl+Wheel)"))
                            .clicked()
                        {
                            self.zoom = 1.0;
                        }
                    });
                });
            });
    }

    fn draw_dock_placement_menu(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.label(RichText::new(lang.t("Bilderpool", "Image pool")).strong());
        for (pos, lbl) in [
            (DockEdge::Left, lang.t("Links angedockt", "Docked left")),
            (DockEdge::Bottom, lang.t("Unten angedockt", "Docked bottom")),
            (DockEdge::Hidden, lang.t("Ausgeblendet", "Hidden")),
        ] {
            if ui.radio(self.pool_position == pos, lbl).clicked() {
                self.pool_position = pos;
                if pos == DockEdge::Left {
                    self.left_dock_collapsed = false;
                } else if pos == DockEdge::Bottom {
                    self.bottom_dock_collapsed = false;
                }
                ui.close_menu();
            }
        }
        ui.separator();
        ui.label(RichText::new(lang.t("Seitenliste", "Sheet list")).strong());
        for (pos, lbl) in [
            (DockEdge::Bottom, lang.t("Unten angedockt", "Docked bottom")),
            (DockEdge::Left, lang.t("Links angedockt", "Docked left")),
            (DockEdge::Hidden, lang.t("Ausgeblendet", "Hidden")),
        ] {
            if ui.radio(self.page_list_position == pos, lbl).clicked() {
                self.page_list_position = pos;
                if pos == DockEdge::Left {
                    self.left_dock_collapsed = false;
                } else if pos == DockEdge::Bottom {
                    self.bottom_dock_collapsed = false;
                }
                ui.close_menu();
            }
        }
    }

    // -------------------------------------------------------------------------
    // Collapsible Left & Bottom Docks
    // -------------------------------------------------------------------------

    fn draw_left_dock(&mut self, ctx: &Context, has_pool: bool, has_pages: bool) {
        let t = self.tokens;
        let lang = self.lang;

        if self.left_dock_collapsed {
            let tip = match (has_pool, has_pages) {
                (true, true) => lang.t(
                    "Linkes Dock ausklappen: Bilderpool & Seitenliste (F9)",
                    "Expand left dock: image pool & sheet list (F9)",
                ),
                (true, false) => {
                    lang.t("Bilderpool links ausklappen (F9)", "Expand image pool (F9)")
                }
                (false, true) => lang.t(
                    "Seitenliste links ausklappen (F9)",
                    "Expand sheet list (F9)",
                ),
                (false, false) => lang.t("Linkes Dock ausklappen (F9)", "Expand left dock (F9)"),
            };
            let badge = match (has_pool, has_pages) {
                (true, true) => "▶\n\n🖼\n\n📄",
                (true, false) => "▶\n\n🖼",
                (false, true) => "▶\n\n📄",
                (false, false) => "▶",
            };
            egui::SidePanel::left("left_dock_collapsed_strip")
                .exact_width(24.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(t.dock)
                        .inner_margin(egui::Margin::ZERO)
                        .stroke(Stroke::NONE),
                )
                .show(ctx, |ui| {
                    let full_r = ui.max_rect();
                    let resp = ui
                        .interact(
                            full_r,
                            egui::Id::new("left_dock_expand_btn"),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    if resp.hovered() {
                        ui.painter()
                            .rect_filled(full_r, CornerRadius::ZERO, t.hover);
                    }
                    ui.painter().vline(
                        full_r.max.x,
                        full_r.y_range(),
                        Stroke::new(1.0_f32, t.separator),
                    );
                    ui.painter().text(
                        Pos2::new(full_r.center().x, full_r.min.y + 18.0),
                        Align2::CENTER_TOP,
                        badge,
                        FontId::proportional(12.0),
                        if resp.hovered() { t.accent } else { t.text_dim },
                    );
                    if resp.clicked() {
                        self.left_dock_collapsed = false;
                    }
                });
            return;
        }

        egui::SidePanel::left("left_dock_panel")
            .default_width(264.0)
            .min_width(205.0)
            .max_width(420.0)
            .frame(
                egui::Frame::new()
                    .fill(t.dock)
                    .inner_margin(egui::Margin::same(8))
                    .stroke(Stroke::new(1.0_f32, t.separator)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if has_pool && has_pages {
                        ui.selectable_value(
                            &mut self.active_left_tab,
                            LeftDockTab::Pool,
                            lang.t("Bilderpool", "Image pool"),
                        );
                        ui.selectable_value(
                            &mut self.active_left_tab,
                            LeftDockTab::Pages,
                            lang.t("Seitenliste", "Sheet list"),
                        );
                    } else if has_pool {
                        ui.label(
                            RichText::new(lang.t("Bilderpool", "Image pool"))
                                .strong()
                                .color(t.text),
                        );
                    } else {
                        ui.label(
                            RichText::new(lang.t("Seitenliste", "Sheet list"))
                                .strong()
                                .color(t.text),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_sized(
                                [22.0, 24.0],
                                egui::Button::new(RichText::new("◀").color(t.text_dim))
                                    .frame(false),
                            )
                            .on_hover_text(
                                lang.t("Linkes Dock einklappen (F9)", "Collapse left dock (F9)"),
                            )
                            .clicked()
                        {
                            self.left_dock_collapsed = true;
                        }
                    });
                });
                ui.separator();

                let show_pool =
                    has_pool && (!has_pages || self.active_left_tab == LeftDockTab::Pool);
                if show_pool {
                    self.draw_filmstrip_contents(ui, false);
                } else {
                    self.draw_page_list_contents(ui, false);
                }
            });
    }

    fn draw_bottom_dock_panel(&mut self, ctx: &Context, has_pool: bool, has_pages: bool) {
        let t = self.tokens;
        let lang = self.lang;

        if self.bottom_dock_collapsed {
            let label = match (has_pages, has_pool) {
                (true, true) => lang.t(
                    "▲  Seitenliste & Bilderpool ausklappen (F8)",
                    "▲  Expand sheet list & image pool (F8)",
                ),
                (true, false) => lang.t(
                    "▲  Seitenliste ausklappen (F8)",
                    "▲  Expand sheet list (F8)",
                ),
                (false, true) => {
                    lang.t("▲  Bilderpool ausklappen (F8)", "▲  Expand image pool (F8)")
                }
                (false, false) => lang.t("▲  Ausklappen (F8)", "▲  Expand (F8)"),
            };
            egui::TopBottomPanel::bottom("bottom_dock_collapsed_strip")
                .exact_height(24.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(t.dock)
                        .inner_margin(egui::Margin::ZERO)
                        .stroke(Stroke::NONE),
                )
                .show(ctx, |ui| {
                    let full_r = ui.max_rect();
                    let resp = ui
                        .interact(
                            full_r,
                            egui::Id::new("bottom_dock_expand_btn"),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(label);
                    if resp.hovered() {
                        ui.painter()
                            .rect_filled(full_r, CornerRadius::ZERO, t.hover);
                    }
                    ui.painter().hline(
                        full_r.x_range(),
                        full_r.min.y,
                        Stroke::new(1.0_f32, t.separator),
                    );
                    ui.painter().text(
                        full_r.center(),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(11.5),
                        if resp.hovered() { t.accent } else { t.text_dim },
                    );
                    if resp.clicked() {
                        self.bottom_dock_collapsed = false;
                    }
                });
            return;
        }

        egui::TopBottomPanel::bottom("bottom_dock_panel")
            .default_height(136.0)
            .min_height(112.0)
            .frame(
                egui::Frame::new()
                    .fill(t.dock)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .stroke(Stroke::new(1.0_f32, t.separator)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if has_pool && has_pages {
                        ui.selectable_value(
                            &mut self.active_bottom_tab,
                            LeftDockTab::Pages,
                            lang.t("Seitenliste", "Sheet list"),
                        );
                        ui.selectable_value(
                            &mut self.active_bottom_tab,
                            LeftDockTab::Pool,
                            lang.t("Bilderpool", "Image pool"),
                        );
                    } else if has_pages {
                        ui.label(
                            RichText::new(format!(
                                "{} — {} {} ({} {})",
                                lang.t("Seitenliste", "Sheet list"),
                                self.session.project.page_count,
                                lang.t("Seiten", "pages"),
                                self.session.project.page_count / 4,
                                lang.t("Bögen", "sheets")
                            ))
                            .strong()
                            .color(t.text),
                        );
                    } else {
                        ui.label(
                            RichText::new(lang.t("Bilderpool", "Image pool"))
                                .strong()
                                .color(t.text),
                        );
                    }

                    if has_pages {
                        ui.separator();
                        if ui.small_button(lang.t("+4 Seiten", "+4 Pages")).clicked() {
                            self.run_cmd(ZineCommand::AddPages4);
                        }
                        if ui
                            .add_enabled(
                                self.session.project.page_count >= 8,
                                egui::Button::new(lang.t("-4 Seiten", "-4 Pages")).small(),
                            )
                            .clicked()
                        {
                            self.run_cmd(ZineCommand::RemovePages4);
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_sized(
                                [22.0, 24.0],
                                egui::Button::new(RichText::new("▼").color(t.text_dim))
                                    .frame(false),
                            )
                            .on_hover_text(
                                lang.t("Unteres Dock einklappen (F8)", "Collapse bottom dock (F8)"),
                            )
                            .clicked()
                        {
                            self.bottom_dock_collapsed = true;
                        }
                    });
                });
                ui.add_space(4.0);

                let show_pages =
                    has_pages && (!has_pool || self.active_bottom_tab == LeftDockTab::Pages);
                if show_pages {
                    self.draw_page_list_contents(ui, true);
                } else {
                    self.draw_filmstrip_contents(ui, true);
                }
            });
    }

    // -------------------------------------------------------------------------
    // LumaPrint-exact Bilderpool (No Swap button, Drag & Drop placement)
    // -------------------------------------------------------------------------

    fn draw_filmstrip_contents(&mut self, ui: &mut Ui, is_horizontal: bool) {
        let lang = self.lang;
        let t = self.tokens;

        if is_horizontal {
            ui.horizontal(|ui| {
                if ui
                    .small_button(lang.t("➕ Hinzufügen", "➕ Add"))
                    .on_hover_text(lang.t(
                        "Bilder zum Bilderpool hinzufügen (oder per Drag & Drop hineinziehen)",
                        "Choose images to add to the image pool (or drag and drop them here)",
                    ))
                    .clicked()
                {
                    self.action_import_photos_dialog();
                }
                if ui
                    .small_button(lang.t("🪄 Auf Bögen verteilen", "🪄 Distribute onto sheets"))
                    .on_hover_text(lang.t(
                        "Verteilt nicht platzierte Bilder automatisch auf freie Slots",
                        "Automatically distributes unplaced pool images onto free slots",
                    ))
                    .clicked()
                {
                    self.run_cmd(ZineCommand::AutoDistributePoolImages {
                        only_unassigned: true,
                    });
                }
                ui.checkbox(
                    &mut self.pool_unused_only,
                    lang.t("Nur nicht platzierte zeigen", "Show unplaced only"),
                );
            });
            ui.add_space(2.0);
        } else {
            ui.horizontal(|ui| {
                if ui
                    .button(lang.t("➕ Hinzufügen", "➕ Add"))
                    .on_hover_text(lang.t(
                        "Bilder zum Bilderpool hinzufügen (oder per Drag & Drop hineinziehen)",
                        "Choose images to add to the image pool (or drag and drop them here)",
                    ))
                    .clicked()
                {
                    self.action_import_photos_dialog();
                }
                if ui
                    .button(lang.t("🪄 Auf Bögen verteilen", "🪄 Distribute onto sheets"))
                    .on_hover_text(lang.t(
                        "Verteilt nicht platzierte Bilder automatisch auf freie Slots",
                        "Automatically distributes unplaced pool images onto free slots",
                    ))
                    .clicked()
                {
                    self.run_cmd(ZineCommand::AutoDistributePoolImages {
                        only_unassigned: true,
                    });
                }
            });
            ui.add_space(2.0);
            ui.checkbox(
                &mut self.pool_unused_only,
                lang.t("Nur nicht platzierte zeigen", "Show unplaced only"),
            );
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
        }

        let usage = self.session.project.photo_usage_counts();
        let assets: Vec<_> = self
            .session
            .project
            .photo_pool
            .assets
            .values()
            .cloned()
            .collect();

        if assets.is_empty() {
            ui.label(
                RichText::new(lang.t(
                    "Bilder hierher ziehen oder '➕ Hinzufügen' klicken.",
                    "Drag images here or click '➕ Add'.",
                ))
                .small()
                .color(t.text_dim),
            );
            self.last_pool_rect = ui.max_rect();
            return;
        }

        let mut double_clicked_asset: Option<AssetId> = None;

        let scroll_rect = if is_horizontal {
            egui::ScrollArea::horizontal()
                .drag_to_scroll(false)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let card_w = 188.0_f32;
                        let card_h = (ui.available_height() - 6.0).clamp(64.0, 96.0);
                        let thumb_w = ((card_h - 8.0) * 1.15).clamp(56.0, 86.0);
                        let thumb_h = (card_h - 8.0).max(46.0);

                        for asset in &assets {
                            let count = usage.get(&asset.id).copied().unwrap_or(0);
                            if self.pool_unused_only && count > 0 {
                                continue;
                            }
                            let (rect, resp) = ui.allocate_exact_size(
                                Vec2::new(card_w, card_h),
                                Sense::click_and_drag(),
                            );
                            let pages_str = self.format_asset_pages(asset.id);
                            self.paint_and_interact_pool_item(
                                ui,
                                asset,
                                count,
                                &pages_str,
                                rect,
                                Vec2::new(thumb_w, thumb_h),
                                resp,
                                &mut double_clicked_asset,
                            );
                        }
                    });
                })
                .inner_rect
        } else {
            egui::ScrollArea::vertical()
                .drag_to_scroll(false)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let row_w = (ui.available_width() - 4.0).max(160.0);
                    let thumb_w = (row_w - 150.0).clamp(64.0, 120.0);
                    let thumb_h = (thumb_w * 0.72).round();
                    let row_h = (thumb_h + 6.0).max(52.0);

                    for (idx, asset) in assets.iter().enumerate() {
                        let count = usage.get(&asset.id).copied().unwrap_or(0);
                        if self.pool_unused_only && count > 0 {
                            continue;
                        }
                        let (rect, resp) = ui
                            .allocate_exact_size(Vec2::new(row_w, row_h), Sense::click_and_drag());
                        let pages_str = self.format_asset_pages(asset.id);
                        self.paint_and_interact_pool_item(
                            ui,
                            asset,
                            count,
                            &pages_str,
                            rect,
                            Vec2::new(thumb_w, thumb_h),
                            resp,
                            &mut double_clicked_asset,
                        );
                        if idx + 1 < assets.len() {
                            ui.add_space(4.0);
                            ui.separator();
                            ui.add_space(4.0);
                        }
                    }
                })
                .inner_rect
        };

        self.last_pool_rect = scroll_rect;

        // Visual orange drop-back border when dragging a placed slot image back over the pool
        if let Some(DragPayload::SlotImage { .. }) = self.active_drag {
            if self
                .last_drag_pos
                .is_some_and(|p| self.last_pool_rect.contains(p))
            {
                ui.painter().rect_stroke(
                    scroll_rect.shrink(2.0),
                    CornerRadius::same(4),
                    Stroke::new(2.0_f32, Color32::from_rgb(255, 165, 60)),
                    StrokeKind::Middle,
                );
            }
        }

        if let Some(asset_id) = double_clicked_asset {
            self.place_pool_asset_on_spread(self.active_spread, asset_id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_and_interact_pool_item(
        &mut self,
        ui: &mut Ui,
        asset: &lumazine_doc::PhotoAsset,
        usage_count: usize,
        usage_pages: &str,
        full_row_rect: Rect,
        thumb_size: Vec2,
        row_resp: egui::Response,
        double_clicked_asset: &mut Option<AssetId>,
    ) {
        let t = self.tokens;
        let lang = self.lang;
        let is_sel = self.selected_pool_asset == Some(asset.id);

        let row_resp = row_resp
            .on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_text(lang.t(
                "Auf eine Seite oder einen Bildrahmen ziehen (Doppelklick zum Platzieren)",
                "Drag onto a page or image slot (double-click to place)",
            ));

        let bg_fill = if is_sel {
            t.accent.gamma_multiply(0.20)
        } else if row_resp.hovered() {
            t.hover.gamma_multiply(0.65)
        } else {
            Color32::TRANSPARENT
        };

        let painter = ui.painter();
        if bg_fill != Color32::TRANSPARENT {
            painter.rect_filled(full_row_rect, CornerRadius::same(4), bg_fill);
        }

        let thumb_rect = Rect::from_min_size(
            Pos2::new(full_row_rect.min.x + 3.0, full_row_rect.min.y + 3.0),
            thumb_size,
        );
        painter.rect_filled(thumb_rect, CornerRadius::same(2), t.canvas);

        if let Some(tex) = self.thumb_textures.get(&asset.id) {
            let inner = thumb_rect.shrink(2.0);
            let draw_size = fit_aspect(
                asset.width_px as f32,
                asset.height_px as f32,
                inner.width(),
                inner.height(),
            );
            let draw_rect = Rect::from_center_size(inner.center(), draw_size);
            painter.image(
                tex.id(),
                draw_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        let border_stroke = if is_sel {
            Stroke::new(1.5_f32, t.accent)
        } else if usage_count > 0 {
            Stroke::new(1.2_f32, PLACED_GREEN)
        } else {
            Stroke::new(1.0_f32, t.field_border)
        };
        painter.rect_stroke(
            thumb_rect,
            CornerRadius::same(2),
            border_stroke,
            StrokeKind::Middle,
        );

        let text_x = thumb_rect.max.x + 8.0;
        let text_top = thumb_rect.min.y + 2.0;
        painter.text(
            Pos2::new(text_x, text_top),
            Align2::LEFT_TOP,
            truncate_label(&asset.display_name, 18),
            FontId::proportional(12.0),
            if is_sel { t.accent } else { t.text },
        );
        painter.text(
            Pos2::new(text_x, text_top + 16.0),
            Align2::LEFT_TOP,
            format!("{}×{}", asset.width_px, asset.height_px),
            FontId::proportional(10.5),
            t.text_dim,
        );

        let (badge_txt, badge_col) = if usage_count == 0 {
            (
                lang.t("○ Nicht platziert", "○ Not placed").to_string(),
                t.text_faint,
            )
        } else if usage_count == 1 {
            (
                format!("● {} ({usage_pages})", lang.t("Platziert", "Placed")),
                Color32::from_rgb(80, 210, 130),
            )
        } else {
            (
                format!("● {usage_count}× ({usage_pages})"),
                Color32::from_rgb(90, 195, 255),
            )
        };
        painter.text(
            Pos2::new(text_x, text_top + 31.0),
            Align2::LEFT_TOP,
            badge_txt,
            FontId::proportional(10.5),
            badge_col,
        );

        if row_resp.clicked() {
            self.selected_pool_asset = Some(asset.id);
        }
        if row_resp.double_clicked() {
            *double_clicked_asset = Some(asset.id);
        }
        if row_resp.drag_started() || (row_resp.dragged() && self.active_drag.is_none()) {
            self.active_drag = Some(DragPayload::PoolImage(asset.id));
            self.selected_pool_asset = Some(asset.id);
        }

        let asset_id = asset.id;
        row_resp.context_menu(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let spread_idx = self.active_spread;
            if ui
                .button(lang.t(
                    "📥 Auf aktive Seite / Slot legen",
                    "📥 Put on active spread / slot",
                ))
                .clicked()
            {
                self.place_pool_asset_on_spread(spread_idx, asset_id);
                ui.close_menu();
            }
            ui.separator();
            if ui
                .button(lang.t("↻ 90° nach rechts drehen", "↻ Rotate 90° right"))
                .clicked()
            {
                self.transform_asset_instances(asset_id, 1, false, false);
                ui.close_menu();
            }
            if ui
                .button(lang.t("↺ 90° nach links drehen", "↺ Rotate 90° left"))
                .clicked()
            {
                self.transform_asset_instances(asset_id, 3, false, false);
                ui.close_menu();
            }
            if ui
                .button(lang.t("↔ Horizontal spiegeln", "↔ Flip horizontally"))
                .clicked()
            {
                self.transform_asset_instances(asset_id, 0, true, false);
                ui.close_menu();
            }
            if ui
                .button(lang.t("↕ Vertikal spiegeln", "↕ Flip vertically"))
                .clicked()
            {
                self.transform_asset_instances(asset_id, 0, false, true);
                ui.close_menu();
            }
            ui.separator();
            if ui
                .button(lang.t("🗑 Aus Bilderpool entfernen", "🗑 Remove from image pool"))
                .clicked()
            {
                self.run_cmd(ZineCommand::RemovePhotoFromPool(asset_id));
                self.thumb_textures.remove(&asset_id);
                if self.selected_pool_asset == Some(asset_id) {
                    self.selected_pool_asset = None;
                }
                ui.close_menu();
            }
        });
    }

    fn transform_asset_instances(
        &mut self,
        asset_id: AssetId,
        rot_quarter_delta: u8,
        toggle_flip_h: bool,
        toggle_flip_v: bool,
    ) {
        let targets: Vec<(usize, lumazine_doc::ImageSlot)> = self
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

        for (si, s) in targets {
            self.run_cmd(ZineCommand::UpdateSlotCrop {
                spread_index: si,
                slot_id: s.id,
                fit: s.fit,
                pan_x: s.pan_x,
                pan_y: s.pan_y,
                zoom: s.zoom,
                rotation_quarter_turns: (s.rotation_quarter_turns + rot_quarter_delta) % 4,
                flip_horizontal: if toggle_flip_h {
                    !s.flip_horizontal
                } else {
                    s.flip_horizontal
                },
                flip_vertical: if toggle_flip_v {
                    !s.flip_vertical
                } else {
                    s.flip_vertical
                },
            });
        }
    }

    fn format_asset_pages(&self, asset_id: AssetId) -> String {
        let mut labels = Vec::new();
        for (idx, spread) in self.session.project.spreads.iter().enumerate() {
            let count = spread
                .image_slots
                .iter()
                .filter(|s| s.asset_id == Some(asset_id))
                .count();
            if count > 0 {
                if idx == 0 {
                    labels.push(self.lang.t("Umschlag", "Cover").to_string());
                } else {
                    labels.push(format!(
                        "S.{}/{}",
                        spread.left_page_number, spread.right_page_number
                    ));
                }
            }
        }
        labels.join(", ")
    }

    // -------------------------------------------------------------------------
    // LumaPrint-exact Seitenliste with Live Miniature Spread Previews
    // -------------------------------------------------------------------------

    fn draw_page_list_contents(&mut self, ui: &mut Ui, is_horizontal: bool) {
        let t = self.tokens;
        let lang = self.lang;
        let spread_count = self.session.project.spreads.len();
        let center_idx = self.session.project.center_spread_index();
        let card_size = if is_horizontal {
            Vec2::new(132.0, 92.0)
        } else {
            Vec2::new((ui.available_width() - 8.0).max(160.0), 96.0)
        };

        let scroll = if is_horizontal {
            egui::ScrollArea::horizontal().drag_to_scroll(false)
        } else {
            egui::ScrollArea::vertical().drag_to_scroll(false)
        };

        scroll.show(ui, |ui| {
            let paint_all = |ui: &mut Ui, this: &mut Self| {
                for idx in 0..spread_count {
                    let is_active =
                        this.active_spread == idx && this.canvas_mode == CanvasMode::SpreadEditor;
                    let (card_rect, card_resp) = ui.allocate_exact_size(card_size, Sense::click());
                    this.last_page_card_rects.push((idx, card_rect));

                    let p = ui.painter();
                    let bg = if is_active {
                        t.accent.gamma_multiply(0.22)
                    } else if card_resp.hovered() {
                        t.hover
                    } else {
                        t.field
                    };
                    p.rect_filled(card_rect, CornerRadius::same(4), bg);
                    let border = if is_active {
                        Stroke::new(2.0_f32, t.accent)
                    } else if idx == center_idx {
                        Stroke::new(1.2_f32, t.success)
                    } else {
                        Stroke::new(1.0_f32, t.field_border)
                    };
                    p.rect_stroke(card_rect, CornerRadius::same(4), border, StrokeKind::Middle);

                    // Miniature rendered spread thumbnail inside card (matching LumaPrint!)
                    let thumb_box = Rect::from_min_max(
                        Pos2::new(card_rect.min.x + 8.0, card_rect.min.y + 5.0),
                        Pos2::new(card_rect.max.x - 8.0, card_rect.max.y - 22.0),
                    );
                    if let Some(tex) = this.spread_thumb_textures.get(&idx) {
                        let sz = tex.size_vec2().max(Vec2::splat(1.0));
                        let sc = (thumb_box.width() / sz.x).min(thumb_box.height() / sz.y);
                        let r = Rect::from_center_size(thumb_box.center(), sz * sc);
                        p.image(
                            tex.id(),
                            r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        p.rect_stroke(
                            r,
                            CornerRadius::ZERO,
                            Stroke::new(1.0_f32, t.field_border),
                            StrokeKind::Middle,
                        );
                        // Subtle center fold hairline inside thumbnail
                        p.line_segment(
                            [
                                Pos2::new(r.center().x, r.top()),
                                Pos2::new(r.center().x, r.bottom()),
                            ],
                            Stroke::new(
                                0.8_f32,
                                Color32::from_rgba_unmultiplied(120, 120, 120, 130),
                            ),
                        );
                    } else {
                        p.rect_filled(thumb_box, CornerRadius::ZERO, Color32::WHITE);
                    }

                    let spread = &this.session.project.spreads[idx];
                    let filled = spread
                        .image_slots
                        .iter()
                        .filter(|s| s.asset_id.is_some())
                        .count();
                    let total = spread.image_slots.len();
                    let caption = if idx == 0 {
                        format!(
                            "{} [{}/{}] ({filled}/{total})",
                            lang.t("Umschlag", "Cover"),
                            spread.left_page_number,
                            spread.right_page_number
                        )
                    } else if idx == center_idx {
                        format!(
                            "★ {}-{} ({filled}/{total})",
                            spread.left_page_number, spread.right_page_number
                        )
                    } else {
                        format!(
                            "S. {}-{} ({filled}/{total})",
                            spread.left_page_number, spread.right_page_number
                        )
                    };
                    p.text(
                        Pos2::new(card_rect.center().x, card_rect.max.y - 10.0),
                        Align2::CENTER_CENTER,
                        caption,
                        FontId::proportional(10.5),
                        if is_active { t.accent } else { t.text },
                    );

                    // Drag hover highlight when dragging a pool photo over a spread card
                    if matches!(this.active_drag, Some(DragPayload::PoolImage(_)))
                        && this
                            .last_drag_pos
                            .is_some_and(|pos| card_rect.contains(pos))
                    {
                        p.rect_stroke(
                            card_rect,
                            CornerRadius::same(4),
                            Stroke::new(2.0_f32, t.accent),
                            StrokeKind::Middle,
                        );
                    }

                    if card_resp.clicked() {
                        this.active_spread = idx;
                        this.canvas_mode = CanvasMode::SpreadEditor;
                        this.editing_text_slot = None;
                        this.selected_image_slot = None;
                        this.preview_dirty = true;
                    }
                }

                // Dashed "+ 4 Seiten" tile at the end (matching LumaPrint's "+ Neuer Bogen" card)
                let (add_rect, add_resp) = ui.allocate_exact_size(card_size, Sense::click());
                let p = ui.painter();
                p.rect_filled(add_rect, CornerRadius::same(4), t.field.gamma_multiply(0.6));
                draw_dashed_rect(
                    p,
                    add_rect.shrink(3.0),
                    6.0,
                    4.0,
                    Stroke::new(1.2_f32, t.field_border),
                );
                p.text(
                    add_rect.center(),
                    Align2::CENTER_CENTER,
                    lang.t("+ 4\nSeiten", "+ 4\nPages"),
                    FontId::proportional(11.5),
                    t.text_dim,
                );
                if add_resp
                    .on_hover_text(lang.t(
                        "4 neue Seiten (1 Bogen) hinzufügen",
                        "Add 4 new pages (1 sheet)",
                    ))
                    .clicked()
                {
                    this.run_cmd(ZineCommand::AddPages4);
                }
            };

            if is_horizontal {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    paint_all(ui, self);
                });
            } else {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    paint_all(ui, self);
                });
            }
        });
    }

    // -------------------------------------------------------------------------
    // Center Canvas: Crisp Vector Text + Direct On-Page Editing + Distinct Image/Text Frames
    // -------------------------------------------------------------------------

    fn draw_central_canvas(&mut self, ctx: &Context) {
        let t = self.tokens;
        let lang = self.lang;
        // Neutral calibrated canvas surround matching LumaPrint (#27292D)
        let canvas_backdrop = Color32::from_rgb(0x27, 0x29, 0x2D);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(canvas_backdrop).inner_margin(8.0))
            .show(ctx, |ui| {
                match self.canvas_mode {
                    CanvasMode::SpreadEditor => {
                        self.draw_canvas_top_action_strip(ui);
                    }
                    CanvasMode::ImposedSheetPreview => {
                        let sheets = impose_saddle_stitch(self.session.project.page_count)
                            .unwrap_or_default();
                        let sheet_count = sheets.len();
                        let side_count = sheet_count * 2;
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 32.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                egui::ScrollArea::horizontal()
                                    .id_salt("imposed_sheet_bar_scroll")
                                    .show(ui, |ui| {
                                        ui.horizontal_centered(|ui| {
                                            ui.label(
                                                RichText::new(if lang == UiLang::De {
                                                    format!(
                                                        "{sheet_count} Blätter ({side_count} Druckseiten):"
                                                    )
                                                } else {
                                                    format!(
                                                        "{sheet_count} sheets ({side_count} printed sides):"
                                                    )
                                                })
                                                .color(t.text_dim),
                                            );
                                            for (i, sheet) in sheets.iter().enumerate() {
                                                if i > 0 {
                                                    ui.separator();
                                                }
                                                let sides = [
                                                    (SheetSide::Front, sheet.front),
                                                    (SheetSide::Back, sheet.back),
                                                ];
                                                for (side, sp) in sides {
                                                    let active = self.active_sheet_index
                                                        == sheet.sheet_index
                                                        && self.active_sheet_side == side;
                                                    let side_short = match (lang, side) {
                                                        (UiLang::De, SheetSide::Front) => "V",
                                                        (UiLang::De, SheetSide::Back) => "R",
                                                        (UiLang::En, SheetSide::Front) => "F",
                                                        (UiLang::En, SheetSide::Back) => "B",
                                                    };
                                                    let lbl = format!(
                                                        "{} {}{} ({}|{})",
                                                        lang.t("Blatt", "Sheet"),
                                                        sheet.sheet_index + 1,
                                                        side_short,
                                                        sp.left_page,
                                                        sp.right_page
                                                    );
                                                    let tip = match (lang, side) {
                                                        (UiLang::De, SheetSide::Front) => format!(
                                                            "Blatt {}{} · Vorderseite: S. {} | S. {}",
                                                            sheet.sheet_index + 1,
                                                            if sheet.is_cover_sheet {
                                                                " (Umschlag)"
                                                            } else {
                                                                ""
                                                            },
                                                            sp.left_page,
                                                            sp.right_page
                                                        ),
                                                        (UiLang::De, SheetSide::Back) => format!(
                                                            "Blatt {}{} · Rückseite: S. {} | S. {}",
                                                            sheet.sheet_index + 1,
                                                            if sheet.is_cover_sheet {
                                                                " (Umschlag)"
                                                            } else {
                                                                ""
                                                            },
                                                            sp.left_page,
                                                            sp.right_page
                                                        ),
                                                        (UiLang::En, SheetSide::Front) => format!(
                                                            "Sheet {}{} · Front: p. {} | p. {}",
                                                            sheet.sheet_index + 1,
                                                            if sheet.is_cover_sheet {
                                                                " (Cover)"
                                                            } else {
                                                                ""
                                                            },
                                                            sp.left_page,
                                                            sp.right_page
                                                        ),
                                                        (UiLang::En, SheetSide::Back) => format!(
                                                            "Sheet {}{} · Back: p. {} | p. {}",
                                                            sheet.sheet_index + 1,
                                                            if sheet.is_cover_sheet {
                                                                " (Cover)"
                                                            } else {
                                                                ""
                                                            },
                                                            sp.left_page,
                                                            sp.right_page
                                                        ),
                                                    };
                                                    let btn = if active {
                                                        egui::Button::new(
                                                            RichText::new(lbl)
                                                                .strong()
                                                                .color(Color32::WHITE),
                                                        )
                                                        .fill(t.accent)
                                                    } else {
                                                        egui::Button::new(
                                                            RichText::new(lbl).color(t.text),
                                                        )
                                                        .fill(t.field)
                                                    };
                                                    if ui.add(btn).on_hover_text(tip).clicked() {
                                                        self.active_sheet_index = sheet.sheet_index;
                                                        self.active_sheet_side = side;
                                                        self.preview_dirty = true;
                                                    }
                                                }
                                            }
                                        });
                                    });
                            },
                        );
                    }
                }
                ui.add_space(4.0);

                let avail = ui.available_size();
                let ruler_px = if self.show_rulers { 22.0 } else { 0.0 };
                let (phys_w, phys_h) = match self.canvas_mode {
                    CanvasMode::SpreadEditor => {
                        let s = self.session.project.geometry.spread_size();
                        (s.width_mm.max(1.0) as f32, s.height_mm.max(1.0) as f32)
                    }
                    CanvasMode::ImposedSheetPreview => {
                        let s = self.session.project.geometry.sheet_size;
                        (s.width_mm.max(1.0) as f32, s.height_mm.max(1.0) as f32)
                    }
                };

                let base_scale = ((avail.x - ruler_px - 24.0) / phys_w)
                    .min((avail.y - ruler_px - 24.0) / phys_h)
                    .max(0.1);
                let scale = base_scale * self.zoom;
                let draw_w = phys_w * scale;
                let draw_h = phys_h * scale;
                let offset = Vec2::new(
                    ruler_px + ((avail.x - ruler_px - draw_w) * 0.5).max(8.0),
                    ruler_px + ((avail.y - ruler_px - draw_h) * 0.5).max(8.0),
                );

                let (resp, painter) = ui.allocate_painter(avail, Sense::click_and_drag());
                let canvas_rect =
                    Rect::from_min_size(resp.rect.min + offset, Vec2::new(draw_w, draw_h));

                // Paper drop shadow
                painter.rect_filled(
                    canvas_rect.translate(Vec2::new(4.0, 4.0)),
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 70),
                );

                // Rendered 16-bit preview texture
                if let Some(ref tex) = self.preview_texture {
                    painter.image(
                        tex.id(),
                        canvas_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    painter.rect_filled(canvas_rect, CornerRadius::ZERO, Color32::WHITE);
                }
                painter.rect_stroke(
                    canvas_rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, t.separator),
                    StrokeKind::Outside,
                );

                if self.show_rulers {
                    draw_mm_rulers(&painter, resp.rect, canvas_rect, phys_w, phys_h, scale, &t);
                }

                if self.canvas_mode == CanvasMode::SpreadEditor {
                    let is_center = self.session.project.is_center_spread(self.active_spread);
                    let spine_x = canvas_rect.center().x;
                    let spine_col = if is_center { t.success } else { t.warning };
                    draw_dashed_line(
                        &painter,
                        Pos2::new(spine_x, canvas_rect.top()),
                        Pos2::new(spine_x, canvas_rect.bottom()),
                        6.0,
                        4.0,
                        Stroke::new(1.5_f32, spine_col),
                    );

                    if self.show_grid_lines {
                        draw_spread_grid_overlay(
                            &painter,
                            canvas_rect,
                            scale,
                            &self.session.project,
                            self.active_spread,
                            self.grid_view_style,
                            &t,
                        );
                    }

                    if let Some(solved) =
                        solve_spread_layout(&self.session.project, self.active_spread)
                    {
                        let hover_pos = ctx.input(|i| i.pointer.hover_pos());
                        let pointer_pos = hover_pos.or(resp.hover_pos()).or(self.last_drag_pos);
                        let drag_origin = ctx
                            .input(|i| i.pointer.press_origin())
                            .or_else(|| resp.interact_pointer_pos());
                        let mut clicked_image_slot: Option<SlotId> = None;
                        let mut clicked_text_slot: Option<SlotId> = None;
                        let mut clicked_selected_handle = false;
                        let mut inline_text_editor_rect: Option<(SlotId, Rect)> = None;
                        let margins = self.session.project.effective_margins(self.active_spread);
                        let page_cols = self.session.project.page_grid_cols;
                        let page_rows = self.session.project.page_grid_rows;
                        let allow_gutter =
                            is_gutter_crossing_allowed(&self.session.project, self.active_spread);

                        let pos_to_mm = |pos: Pos2| -> (f64, f64) {
                            (
                                f64::from((pos.x - canvas_rect.left()) / scale),
                                f64::from((pos.y - canvas_rect.top()) / scale),
                            )
                        };

                        let pos_to_cell = |pos: Pos2| -> (u8, u8) {
                            let (x_mm, y_mm) = pos_to_mm(pos);
                            snap_point_mm_to_grid_cell(
                                x_mm,
                                y_mm,
                                &self.session.project.geometry,
                                margins,
                                page_cols,
                                page_rows,
                            )
                        };

                        let mm_to_canvas_rect = |rmm: lumaprint_geom::RectMm| -> Rect {
                            Rect::from_min_size(
                                Pos2::new(
                                    canvas_rect.left() + (rmm.x_mm as f32) * scale,
                                    canvas_rect.top() + (rmm.y_mm as f32) * scale,
                                ),
                                Vec2::new(
                                    (rmm.width_mm as f32) * scale,
                                    (rmm.height_mm as f32) * scale,
                                ),
                            )
                        };

                        // Resolve currently selected image or text slot screen rect & grid BEFORE slot loop
                        // so its 14 px handle catch zone & move handle always win over neighboring slots!
                        let selected_handle_target: Option<(
                            SlotId,
                            bool,
                            GridRect,
                            lumaprint_geom::RectMm,
                            Rect,
                        )> = if let Some(sel_id) = self.selected_image_slot {
                            solved
                                .image_rects
                                .iter()
                                .find(|sr| sr.slot_id == sel_id)
                                .and_then(|sr| {
                                    self.session
                                        .project
                                        .spreads
                                        .get(self.active_spread)
                                        .and_then(|s| s.find_image_slot(sel_id))
                                        .map(|sl| {
                                            (
                                                sel_id,
                                                false,
                                                sl.grid,
                                                sr.rect_mm,
                                                mm_to_canvas_rect(sr.rect_mm),
                                            )
                                        })
                                })
                        } else if let Some(tid) = self.editing_text_slot {
                            solved
                                .text_rects
                                .iter()
                                .find(|tr| tr.slot_id == tid)
                                .and_then(|tr| {
                                    self.session
                                        .project
                                        .spreads
                                        .get(self.active_spread)
                                        .and_then(|s| s.find_text_slot(tid))
                                        .map(|sl| {
                                            (
                                                tid,
                                                true,
                                                sl.grid,
                                                tr.rect_mm,
                                                mm_to_canvas_rect(tr.rect_mm),
                                            )
                                        })
                                })
                        } else {
                            None
                        };

                        // Priority 0: Handle hover cursor + press_origin() drag initiation for selected slot
                        if let Some((sel_id, is_text, sel_grid, sel_rect_mm, sel_r)) =
                            selected_handle_target
                        {
                            let mv_rect = move_handle_rect(sel_r, canvas_rect);
                            let mv_hit = mv_rect.expand(6.0);

                            if self.grid_drag.is_none() && self.active_drag.is_none() {
                                if let Some(hpos) = hover_pos {
                                    if mv_hit.contains(hpos) {
                                        ctx.set_cursor_icon(egui::CursorIcon::Grab);
                                    } else if let Some(handle) = hit_test_resize_handles(sel_r, hpos) {
                                        ctx.set_cursor_icon(handle.cursor());
                                    }
                                }
                            }

                            if resp.clicked() {
                                if let Some(pos) = drag_origin {
                                    if mv_hit.contains(pos)
                                        || hit_test_resize_handles(sel_r, pos).is_some()
                                    {
                                        clicked_selected_handle = true;
                                    }
                                }
                            }

                            if resp.drag_started()
                                && self.grid_drag.is_none()
                                && self.active_drag.is_none()
                            {
                                if let Some(orig) = drag_origin {
                                    if mv_hit.contains(orig) {
                                        self.grid_drag = Some(GridDragOp::Move {
                                            slot_id: sel_id,
                                            is_text,
                                            orig: sel_grid,
                                            orig_rect_mm: sel_rect_mm,
                                            grab_mm: pos_to_mm(orig),
                                            preview: sel_grid,
                                        });
                                    } else if let Some(handle) = hit_test_resize_handles(sel_r, orig) {
                                        self.grid_drag = Some(GridDragOp::Resize {
                                            slot_id: sel_id,
                                            is_text,
                                            orig: sel_grid,
                                            handle,
                                            preview: sel_grid,
                                        });
                                    }
                                }
                            }
                        }

                        // 1. IMAGE SLOTS (cool blue/gray frames, interactive 8-handle resize + move handle + drag-drop)
                        let mut hit_any_slot = false;
                        for (idx, srect) in solved.image_rects.iter().enumerate() {
                            let r = mm_to_canvas_rect(srect.rect_mm);
                            self.last_canvas_slot_rects.push((srect.slot_id, r));

                            let slot_opt = self
                                .session
                                .project
                                .spreads
                                .get(self.active_spread)
                                .and_then(|s| s.find_image_slot(srect.slot_id))
                                .cloned();
                            let slot_asset = slot_opt.as_ref().and_then(|s| s.asset_id);
                            let is_empty = slot_asset.is_none();
                            let is_sel = self.selected_image_slot == Some(srect.slot_id);
                            let is_hovered = pointer_pos.is_some_and(|p| r.contains(p));
                            let is_drag_target = self.active_drag.is_some() && is_hovered;
                            if is_hovered {
                                hit_any_slot = true;
                            }

                            if is_drag_target {
                                painter.rect_filled(
                                    r,
                                    CornerRadius::ZERO,
                                    t.accent.gamma_multiply(0.18),
                                );
                                painter.rect_stroke(
                                    r,
                                    CornerRadius::ZERO,
                                    Stroke::new(2.5_f32, t.accent),
                                    StrokeKind::Inside,
                                );
                            } else if is_sel {
                                draw_selection_frame(&painter, r);
                                draw_resize_handles(&painter, r, hover_pos);
                                draw_move_handle(&painter, move_handle_rect(r, canvas_rect), hover_pos);
                            } else if self.show_slot_guides || is_empty || is_hovered {
                                let col = if is_hovered { t.accent } else { t.text_dim };
                                draw_dashed_rect(&painter, r, 6.0, 4.0, Stroke::new(1.1_f32, col));
                                if is_empty {
                                    painter.text(
                                        r.center(),
                                        Align2::CENTER_CENTER,
                                        format!("🖼 + #{}", idx + 1),
                                        FontId::proportional(13.0),
                                        col,
                                    );
                                }
                            }

                            if resp.clicked() && !clicked_selected_handle {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    if r.contains(pos) {
                                        clicked_image_slot = Some(srect.slot_id);
                                    }
                                }
                            }

                            let shift_pan_mod =
                                ctx.input(|i| i.modifiers.shift || i.modifiers.alt);
                            if is_hovered
                                && slot_asset.is_some()
                                && shift_pan_mod
                                && self.grid_drag.is_none()
                                && self.active_drag.is_none()
                            {
                                ctx.set_cursor_icon(egui::CursorIcon::Grab);
                            }

                            // Dragging an empty slot moves it on the grid; dragging a filled slot swaps photos
                            // (unless Shift/Alt is held, which pans the image inside its frame).
                            if resp.drag_started()
                                && self.grid_drag.is_none()
                                && self.active_drag.is_none()
                            {
                                if let Some(pos) = drag_origin {
                                    if r.contains(pos) {
                                        if shift_pan_mod {
                                            if slot_asset.is_some() {
                                                self.selected_image_slot = Some(srect.slot_id);
                                                self.editing_text_slot = None;
                                            }
                                        } else if let Some(asset_id) = slot_asset {
                                            self.active_drag = Some(DragPayload::SlotImage {
                                                spread_index: self.active_spread,
                                                slot_id: srect.slot_id,
                                                asset_id,
                                            });
                                        } else if let Some(ref sl) = slot_opt {
                                            self.selected_image_slot = Some(sl.id);
                                            self.grid_drag = Some(GridDragOp::Move {
                                                slot_id: sl.id,
                                                is_text: false,
                                                orig: sl.grid,
                                                orig_rect_mm: srect.rect_mm,
                                                grab_mm: pos_to_mm(pos),
                                                preview: sl.grid,
                                            });
                                        }
                                    }
                                }
                            }
                        }

                        // Start drag-to-create a new image slot on empty grid area when 12x12 grid is visible
                        if self.show_grid_lines
                            && !hit_any_slot
                            && resp.drag_started()
                            && self.grid_drag.is_none()
                            && self.active_drag.is_none()
                        {
                            if let Some(pos) = drag_origin {
                                if canvas_rect.contains(pos) {
                                    let cell = pos_to_cell(pos);
                                    self.grid_drag = Some(GridDragOp::CreateImage {
                                        anchor_cell: cell,
                                        preview: GridRect::new(cell.0, cell.1, 1, 1),
                                    });
                                }
                            }
                        }

                        // Live update & commit for interactive GridDragOp (Resize / Move / Create)
                        if let Some(mut op) = self.grid_drag {
                            let active_cursor = match op {
                                GridDragOp::Resize { handle, .. } => handle.cursor(),
                                GridDragOp::Move { .. } => egui::CursorIcon::Grabbing,
                                GridDragOp::CreateImage { .. } => egui::CursorIcon::Crosshair,
                            };
                            ctx.set_cursor_icon(active_cursor);

                            let (ptr_pos, released) = ctx.input(|i| {
                                (
                                    i.pointer
                                        .latest_pos()
                                        .or_else(|| i.pointer.interact_pos())
                                        .or_else(|| i.pointer.hover_pos()),
                                    i.pointer.any_released() || !i.pointer.primary_down(),
                                )
                            });
                            if let Some(pos) = ptr_pos {
                                let cur_mm = pos_to_mm(pos);
                                let (cc, cr) = pos_to_cell(pos);
                                let max_c = page_cols.saturating_mul(2);
                                match &mut op {
                                    GridDragOp::Resize {
                                        orig,
                                        handle,
                                        preview,
                                        ..
                                    } => {
                                        *preview = compute_grid_resize_candidate(
                                            *orig,
                                            *handle,
                                            cc,
                                            cr,
                                            page_cols,
                                            page_rows,
                                            allow_gutter,
                                        );
                                    }
                                    GridDragOp::Move {
                                        orig,
                                        orig_rect_mm,
                                        grab_mm,
                                        preview,
                                        ..
                                    } => {
                                        *preview = compute_grid_move_candidate(
                                            *orig,
                                            *orig_rect_mm,
                                            *grab_mm,
                                            cur_mm,
                                            &self.session.project.geometry,
                                            margins,
                                            page_cols,
                                            page_rows,
                                            allow_gutter,
                                        );
                                    }
                                    GridDragOp::CreateImage {
                                        anchor_cell,
                                        preview,
                                    } => {
                                        let c0 = anchor_cell.0.min(cc);
                                        let c1 = anchor_cell.0.max(cc).saturating_add(1).min(max_c);
                                        let r0 = anchor_cell.1.min(cr);
                                        let r1 = anchor_cell.1.max(cr).saturating_add(1).min(page_rows);
                                        let candidate = GridRect::new(
                                            c0,
                                            r0,
                                            c1.saturating_sub(c0).max(1),
                                            r1.saturating_sub(r0).max(1),
                                        );
                                        if allow_gutter || !candidate.crosses_gutter(page_cols) {
                                            *preview = candidate;
                                        }
                                    }
                                }
                            }

                            // Draw live snapped rubberband preview
                            let (prev_grid, prev_col) = match op {
                                GridDragOp::Resize { preview, is_text, .. }
                                | GridDragOp::Move { preview, is_text, .. } => (
                                    preview,
                                    if is_text { TEXT_FRAME_COLOR } else { t.accent },
                                ),
                                GridDragOp::CreateImage { preview, .. } => (preview, t.success),
                            };
                            let pr_mm = project_grid_rect_mm(
                                prev_grid,
                                BleedEdges::NONE,
                                &self.session.project.geometry,
                                margins,
                                page_cols,
                                page_rows,
                            );
                            let pr = mm_to_canvas_rect(pr_mm);
                            painter.rect_filled(pr, CornerRadius::ZERO, prev_col.gamma_multiply(0.18));
                            painter.rect_stroke(
                                pr,
                                CornerRadius::ZERO,
                                Stroke::new(2.0_f32, prev_col),
                                StrokeKind::Inside,
                            );
                            painter.text(
                                pr.center(),
                                Align2::CENTER_CENTER,
                                format!("{}×{}", prev_grid.col_span, prev_grid.row_span),
                                FontId::proportional(12.0),
                                prev_col,
                            );

                            if released {
                                self.grid_drag = None;
                                match op {
                                    GridDragOp::Resize {
                                        slot_id,
                                        is_text,
                                        orig,
                                        preview,
                                        ..
                                    }
                                    | GridDragOp::Move {
                                        slot_id,
                                        is_text,
                                        orig,
                                        preview,
                                        ..
                                    } => {
                                        if preview != orig {
                                            let cmd = if is_text {
                                                ZineCommand::ResizeTextSlot {
                                                    spread_index: self.active_spread,
                                                    slot_id,
                                                    new_grid: preview,
                                                }
                                            } else {
                                                ZineCommand::ResizeImageSlot {
                                                    spread_index: self.active_spread,
                                                    slot_id,
                                                    new_grid: preview,
                                                }
                                            };
                                            self.run_cmd(cmd);
                                        }
                                    }
                                    GridDragOp::CreateImage { preview, .. } => {
                                        self.run_cmd(ZineCommand::AddImageSlot {
                                            spread_index: self.active_spread,
                                            grid: preview,
                                        });
                                        if let Some(last_id) = self
                                            .session
                                            .project
                                            .spreads
                                            .get(self.active_spread)
                                            .and_then(|s| s.image_slots.last())
                                            .map(|s| s.id)
                                        {
                                            self.selected_image_slot = Some(last_id);
                                        }
                                    }
                                }
                            } else {
                                self.grid_drag = Some(op);
                            }
                        }

                        // 2. TEXT SLOTS (crisp resolution-independent vector text + distinct violet T-badge frame + direct on-page editing!)
                        for trect in &solved.text_rects {
                            let r = mm_to_canvas_rect(trect.rect_mm);
                            let Some(tslot) = self
                                .session
                                .project
                                .spreads
                                .get(self.active_spread)
                                .and_then(|s| s.find_text_slot(trect.slot_id))
                                .cloned()
                            else {
                                continue;
                            };
                            let is_editing = self.editing_text_slot == Some(tslot.id);
                            let is_hovered = pointer_pos.is_some_and(|p| r.contains(p));

                            // Text frames: same blue selection while editing as image frames;
                            // violet guide + 'T' badge on hover keep them distinct from image frames.
                            if is_editing {
                                draw_selection_frame(&painter, r);
                                draw_resize_handles(&painter, r, hover_pos);
                                draw_move_handle(&painter, move_handle_rect(r, canvas_rect), hover_pos);
                                inline_text_editor_rect = Some((tslot.id, r));
                            } else {
                                if self.show_slot_guides || is_hovered {
                                    let frame_col = if is_hovered {
                                        TEXT_FRAME_COLOR
                                    } else {
                                        TEXT_FRAME_COLOR.gamma_multiply(0.7)
                                    };
                                    draw_dashed_rect(
                                        &painter,
                                        r,
                                        3.0,
                                        3.0,
                                        Stroke::new(1.2_f32, frame_col),
                                    );
                                    // Crisp "T" pill badge in top-left corner of text frame
                                    let badge_rect = Rect::from_min_size(
                                        Pos2::new(r.left(), (r.top() - 15.0).max(canvas_rect.top())),
                                        Vec2::new(16.0, 14.0),
                                    );
                                    painter.rect_filled(badge_rect, CornerRadius::same(2), frame_col);
                                    painter.text(
                                        badge_rect.center(),
                                        Align2::CENTER_CENTER,
                                        "T",
                                        FontId::proportional(10.0),
                                        Color32::WHITE,
                                    );
                                }

                                // Crisp vector text rendering (never blurry at any zoom!)
                                let font_px =
                                    ((pt_to_mm(f64::from(tslot.font_size_pt)) as f32) * scale)
                                        .clamp(8.0, 120.0);
                                let font_id = FontId::proportional(font_px);
                                let ink = Color32::from_rgb(tslot.color.r, tslot.color.g, tslot.color.b);
                                let (anchor, pos) = match tslot.align {
                                    TextAlign::Left => (Align2::LEFT_TOP, Pos2::new(r.left() + 2.0, r.top() + 2.0)),
                                    TextAlign::Center => (Align2::CENTER_TOP, Pos2::new(r.center().x, r.top() + 2.0)),
                                    TextAlign::Right => (Align2::RIGHT_TOP, Pos2::new(r.right() - 2.0, r.top() + 2.0)),
                                };
                                let display_text = if tslot.text.is_empty() {
                                    lang.t("Text hier eingeben…", "Click to edit text…")
                                } else {
                                    tslot.text.as_str()
                                };
                                let text_col = if tslot.text.is_empty() {
                                    TEXT_FRAME_COLOR.gamma_multiply(0.75)
                                } else {
                                    ink
                                };
                                painter.text(pos, anchor, display_text, font_id, text_col);
                            }

                            if resp.clicked() && !clicked_selected_handle {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    if r.contains(pos) {
                                        clicked_text_slot = Some(tslot.id);
                                    }
                                }
                            }
                        }

                        // Handle click selection (keep current slot when clicking its own handles; otherwise text > image)
                        if !clicked_selected_handle {
                            if let Some(tid) = clicked_text_slot {
                                self.editing_text_slot = Some(tid);
                                self.selected_image_slot = None;
                            } else if let Some(iid) = clicked_image_slot {
                                self.selected_image_slot = Some(iid);
                                self.editing_text_slot = None;
                            } else if resp.clicked() {
                                self.selected_image_slot = None;
                                self.editing_text_slot = None;
                            }
                        }

                        // Render inline on-page TextEdit directly over the active TextSlot!
                        if let Some((tid, rect)) = inline_text_editor_rect {
                            if let Some(tslot) = self
                                .session
                                .project
                                .spreads
                                .get(self.active_spread)
                                .and_then(|s| s.find_text_slot(tid))
                                .cloned()
                            {
                                let mut edited = tslot.text.clone();
                                let font_px =
                                    ((pt_to_mm(f64::from(tslot.font_size_pt)) as f32) * scale)
                                        .clamp(10.0, 96.0);
                                let ink =
                                    Color32::from_rgb(tslot.color.r, tslot.color.g, tslot.color.b);
                                egui::Area::new(egui::Id::new(("inline_text_edit", self.active_spread, tid)))
                                    .fixed_pos(rect.min)
                                    .order(egui::Order::Foreground)
                                    .show(ctx, |ui| {
                                        let te = egui::TextEdit::multiline(&mut edited)
                                            .font(FontId::proportional(font_px))
                                            .text_color(ink)
                                            .frame(false)
                                            .desired_width(rect.width().max(40.0));
                                        let te_resp = ui.add_sized(rect.size().max(Vec2::new(40.0, 24.0)), te);
                                        te_resp.request_focus();
                                    });
                                if edited != tslot.text {
                                    self.run_cmd(ZineCommand::UpdateTextSlot {
                                        spread_index: self.active_spread,
                                        slot_id: tid,
                                        text: edited,
                                        visible: tslot.visible,
                                    });
                                }
                            }
                        }

                        // Shift + Mouse Wheel over occupied image slot -> zoom image inside frame (matching LumaPrint)
                        let shift_scroll = ctx.input(|i| {
                            if i.modifiers.shift && !i.modifiers.ctrl && !i.modifiers.command {
                                if i.raw_scroll_delta.y.abs() > 0.01 {
                                    i.raw_scroll_delta.y
                                } else if i.smooth_scroll_delta.y.abs() > 0.01 {
                                    i.smooth_scroll_delta.y
                                } else if i.raw_scroll_delta.x.abs() > 0.01 {
                                    i.raw_scroll_delta.x
                                } else {
                                    i.smooth_scroll_delta.x
                                }
                            } else {
                                0.0
                            }
                        });
                        if shift_scroll.abs() > 0.01 {
                            if let Some(hpos) = pointer_pos {
                                if let Some(&(slot_id, _)) = self
                                    .last_canvas_slot_rects
                                    .iter()
                                    .find(|(_, r)| r.contains(hpos))
                                {
                                    if let Some(slot) = self
                                        .session
                                        .project
                                        .spreads
                                        .get(self.active_spread)
                                        .and_then(|s| s.find_image_slot(slot_id))
                                        .cloned()
                                    {
                                        if slot.asset_id.is_some() {
                                            let (zoom, (pan_x, pan_y)) = frame_zoom_after_wheel(
                                                f64::from(slot.zoom),
                                                (f64::from(slot.pan_x), f64::from(slot.pan_y)),
                                                slot.fit == ImageFit::Fill,
                                                f64::from(shift_scroll),
                                            );
                                            let new_zoom = zoom as f32;
                                            let (new_pan_x, new_pan_y) = (pan_x as f32, pan_y as f32);
                                            self.selected_image_slot = Some(slot_id);
                                            self.editing_text_slot = None;
                                            self.run_cmd(ZineCommand::UpdateSlotCrop {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                fit: slot.fit,
                                                pan_x: new_pan_x,
                                                pan_y: new_pan_y,
                                                zoom: new_zoom,
                                                rotation_quarter_turns: slot.rotation_quarter_turns,
                                                flip_horizontal: slot.flip_horizontal,
                                                flip_vertical: slot.flip_vertical,
                                            });
                                        }
                                    }
                                }
                            }
                        }

                        // Shift+Drag (or Alt+Drag) pans image inside selected slot (matching LumaPrint)
                        if resp.dragged()
                            && self.grid_drag.is_none()
                            && self.active_drag.is_none()
                            && ctx.input(|i| i.modifiers.shift || i.modifiers.alt)
                        {
                            if let Some(slot_id) = self.selected_image_slot {
                                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                                let delta = resp.drag_delta();
                                if delta.length_sq() > 0.01 {
                                    let slot_r = self
                                        .last_canvas_slot_rects
                                        .iter()
                                        .find(|(id, _)| *id == slot_id)
                                        .map(|(_, r)| *r)
                                        .unwrap_or(canvas_rect);
                                    if let Some(slot) = self
                                        .session
                                        .project
                                        .spreads
                                        .get(self.active_spread)
                                        .and_then(|s| s.find_image_slot(slot_id))
                                        .cloned()
                                    {
                                        let overflows = self.slot_image_overflows(&slot, slot_r);
                                        if slot.asset_id.is_some() && (overflows.0 || overflows.1) {
                                            let (pan_x, pan_y) = frame_pan_after_drag(
                                                (f64::from(slot.pan_x), f64::from(slot.pan_y)),
                                                (
                                                    f64::from(delta.x / slot_r.width().max(4.0)),
                                                    f64::from(delta.y / slot_r.height().max(4.0)),
                                                ),
                                                f64::from(slot.zoom),
                                                overflows,
                                            );
                                            let (new_pan_x, new_pan_y) = (pan_x as f32, pan_y as f32);
                                            self.run_cmd(ZineCommand::UpdateSlotCrop {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                fit: slot.fit,
                                                pan_x: new_pan_x,
                                                pan_y: new_pan_y,
                                                zoom: slot.zoom,
                                                rotation_quarter_turns: slot.rotation_quarter_turns,
                                                flip_horizontal: slot.flip_horizontal,
                                                flip_vertical: slot.flip_vertical,
                                            });
                                        }
                                    }
                                }
                            }
                        }

                        // Select slot under right-click before opening context menu
                        if resp.secondary_clicked() {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                if let Some(&(sid, _)) =
                                    self.last_canvas_slot_rects.iter().find(|(_, r)| r.contains(pos))
                                {
                                    self.selected_image_slot = Some(sid);
                                    self.editing_text_slot = None;
                                }
                            }
                        }

                        // LumaPrint-matched image context menu on canvas slot (with icons, no radio buttons)
                        if let Some(slot_id) = self.selected_image_slot {
                            if let Some(slot) = self
                                .session
                                .project
                                .spreads
                                .get(self.active_spread)
                                .and_then(|s| s.find_image_slot(slot_id))
                                .cloned()
                            {
                                if slot.asset_id.is_some() {
                                    resp.context_menu(|ui| {
                                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                        let fit_lbl = if self.default_image_fit == ImageFit::Fit {
                                            lang.t(
                                                "📐 Bild einpassen (Standard)",
                                                "📐 Fit image (default)",
                                            )
                                        } else {
                                            lang.t("📐 Bild einpassen", "📐 Fit image")
                                        };
                                        let fill_lbl = if self.default_image_fit == ImageFit::Fill {
                                            lang.t(
                                                "⬛ Fläche ausfüllen (Standard)",
                                                "⬛ Fill area (default)",
                                            )
                                        } else {
                                            lang.t("⬛ Fläche ausfüllen", "⬛ Fill area")
                                        };
                                        if ui.button(fit_lbl).clicked() {
                                            self.run_cmd(ZineCommand::UpdateSlotCrop {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                fit: ImageFit::Fit,
                                                pan_x: 0.0,
                                                pan_y: 0.0,
                                                zoom: 1.0,
                                                rotation_quarter_turns: slot.rotation_quarter_turns,
                                                flip_horizontal: slot.flip_horizontal,
                                                flip_vertical: slot.flip_vertical,
                                            });
                                            ui.close_menu();
                                        }
                                        if ui.button(fill_lbl).clicked() {
                                            self.run_cmd(ZineCommand::UpdateSlotCrop {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                fit: ImageFit::Fill,
                                                pan_x: 0.0,
                                                pan_y: 0.0,
                                                zoom: 1.0,
                                                rotation_quarter_turns: slot.rotation_quarter_turns,
                                                flip_horizontal: slot.flip_horizontal,
                                                flip_vertical: slot.flip_vertical,
                                            });
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui
                                            .button(lang.t("↺ 90° nach links drehen", "↺ Rotate 90° left"))
                                            .clicked()
                                        {
                                            self.run_cmd(ZineCommand::UpdateSlotCrop {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                fit: slot.fit,
                                                pan_x: slot.pan_x,
                                                pan_y: slot.pan_y,
                                                zoom: slot.zoom,
                                                rotation_quarter_turns: (slot.rotation_quarter_turns + 3) % 4,
                                                flip_horizontal: slot.flip_horizontal,
                                                flip_vertical: slot.flip_vertical,
                                            });
                                            ui.close_menu();
                                        }
                                        if ui
                                            .button(lang.t("↻ 90° nach rechts drehen", "↻ Rotate 90° right"))
                                            .clicked()
                                        {
                                            self.run_cmd(ZineCommand::UpdateSlotCrop {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                fit: slot.fit,
                                                pan_x: slot.pan_x,
                                                pan_y: slot.pan_y,
                                                zoom: slot.zoom,
                                                rotation_quarter_turns: (slot.rotation_quarter_turns + 1) % 4,
                                                flip_horizontal: slot.flip_horizontal,
                                                flip_vertical: slot.flip_vertical,
                                            });
                                            ui.close_menu();
                                        }
                                        if ui
                                            .button(lang.t("↔ Horizontal spiegeln", "↔ Flip horizontally"))
                                            .clicked()
                                        {
                                            self.run_cmd(ZineCommand::UpdateSlotCrop {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                fit: slot.fit,
                                                pan_x: slot.pan_x,
                                                pan_y: slot.pan_y,
                                                zoom: slot.zoom,
                                                rotation_quarter_turns: slot.rotation_quarter_turns,
                                                flip_horizontal: !slot.flip_horizontal,
                                                flip_vertical: slot.flip_vertical,
                                            });
                                            ui.close_menu();
                                        }
                                        if ui
                                            .button(lang.t("↕ Vertikal spiegeln", "↕ Flip vertically"))
                                            .clicked()
                                        {
                                            self.run_cmd(ZineCommand::UpdateSlotCrop {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                fit: slot.fit,
                                                pan_x: slot.pan_x,
                                                pan_y: slot.pan_y,
                                                zoom: slot.zoom,
                                                rotation_quarter_turns: slot.rotation_quarter_turns,
                                                flip_horizontal: slot.flip_horizontal,
                                                flip_vertical: !slot.flip_vertical,
                                            });
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui
                                            .button(lang.t(
                                                "✕ Bild aus Rahmen entfernen",
                                                "✕ Remove image from slot",
                                            ))
                                            .clicked()
                                        {
                                            self.run_cmd(ZineCommand::AssignPhoto {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                asset_id: None,
                                            });
                                            ui.close_menu();
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
            });
    }

    /// Top canvas image action strip ported 1:1 from `LumaPrint` (`draw_canvas_top_icon_strip`):
    /// frameless 32×32 vector icons for Fit, Fill, Rotate -90°/+90°, Flip H/V, and Remove from slot.
    fn draw_canvas_top_action_strip(&mut self, ui: &mut Ui) {
        let t = self.tokens;
        let lang = self.lang;

        let active_slot = self.selected_image_slot.and_then(|id| {
            self.session
                .project
                .spreads
                .get(self.active_spread)
                .and_then(|s| s.find_image_slot(id))
                .cloned()
        });
        let enabled = active_slot.as_ref().is_some_and(|s| s.asset_id.is_some());

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;

            let is_fit = active_slot.as_ref().is_some_and(|s| {
                s.asset_id.is_some() && s.fit == ImageFit::Fit && (s.zoom - 1.0).abs() < 0.01
            });
            let is_fill = active_slot.as_ref().is_some_and(|s| {
                s.asset_id.is_some() && s.fit == ImageFit::Fill && (s.zoom - 1.0).abs() < 0.01
            });
            let is_flip_h = active_slot.as_ref().is_some_and(|s| s.flip_horizontal);
            let is_flip_v = active_slot.as_ref().is_some_and(|s| s.flip_vertical);

            if draw_frameless_canvas_icon(ui, &t, CanvasActionIcon::FitSlot, enabled, is_fit)
                .on_hover_text(lang.t(
                    "Bild einpassen (gesamtes Bild im Rahmen sichtbar)",
                    "Fit image (entire image visible in slot)",
                ))
                .clicked()
            {
                if let Some(s) = active_slot.as_ref() {
                    self.run_cmd(ZineCommand::UpdateSlotCrop {
                        spread_index: self.active_spread,
                        slot_id: s.id,
                        fit: ImageFit::Fit,
                        pan_x: 0.0,
                        pan_y: 0.0,
                        zoom: 1.0,
                        rotation_quarter_turns: s.rotation_quarter_turns,
                        flip_horizontal: s.flip_horizontal,
                        flip_vertical: s.flip_vertical,
                    });
                }
            }

            if draw_frameless_canvas_icon(ui, &t, CanvasActionIcon::FillSlot, enabled, is_fill)
                .on_hover_text(lang.t(
                    "Fläche ausfüllen (Rahmen vollständig ausfüllen)",
                    "Fill area (fill the slot completely)",
                ))
                .clicked()
            {
                if let Some(s) = active_slot.as_ref() {
                    self.run_cmd(ZineCommand::UpdateSlotCrop {
                        spread_index: self.active_spread,
                        slot_id: s.id,
                        fit: ImageFit::Fill,
                        pan_x: 0.0,
                        pan_y: 0.0,
                        zoom: 1.0,
                        rotation_quarter_turns: s.rotation_quarter_turns,
                        flip_horizontal: s.flip_horizontal,
                        flip_vertical: s.flip_vertical,
                    });
                }
            }

            ui.separator();

            if draw_frameless_canvas_icon(ui, &t, CanvasActionIcon::RotateLeft, enabled, false)
                .on_hover_text(lang.t("90° nach links drehen (-90°)", "Rotate 90° left (-90°)"))
                .clicked()
            {
                if let Some(s) = active_slot.as_ref() {
                    self.run_cmd(ZineCommand::UpdateSlotCrop {
                        spread_index: self.active_spread,
                        slot_id: s.id,
                        fit: s.fit,
                        pan_x: s.pan_x,
                        pan_y: s.pan_y,
                        zoom: s.zoom,
                        rotation_quarter_turns: (s.rotation_quarter_turns + 3) % 4,
                        flip_horizontal: s.flip_horizontal,
                        flip_vertical: s.flip_vertical,
                    });
                }
            }

            if draw_frameless_canvas_icon(ui, &t, CanvasActionIcon::RotateRight, enabled, false)
                .on_hover_text(lang.t("90° nach rechts drehen (+90°)", "Rotate 90° right (+90°)"))
                .clicked()
            {
                if let Some(s) = active_slot.as_ref() {
                    self.run_cmd(ZineCommand::UpdateSlotCrop {
                        spread_index: self.active_spread,
                        slot_id: s.id,
                        fit: s.fit,
                        pan_x: s.pan_x,
                        pan_y: s.pan_y,
                        zoom: s.zoom,
                        rotation_quarter_turns: (s.rotation_quarter_turns + 1) % 4,
                        flip_horizontal: s.flip_horizontal,
                        flip_vertical: s.flip_vertical,
                    });
                }
            }

            if draw_frameless_canvas_icon(
                ui,
                &t,
                CanvasActionIcon::FlipHorizontal,
                enabled,
                is_flip_h,
            )
            .on_hover_text(lang.t("Horizontal spiegeln", "Flip horizontally"))
            .clicked()
            {
                if let Some(s) = active_slot.as_ref() {
                    self.run_cmd(ZineCommand::UpdateSlotCrop {
                        spread_index: self.active_spread,
                        slot_id: s.id,
                        fit: s.fit,
                        pan_x: s.pan_x,
                        pan_y: s.pan_y,
                        zoom: s.zoom,
                        rotation_quarter_turns: s.rotation_quarter_turns,
                        flip_horizontal: !s.flip_horizontal,
                        flip_vertical: s.flip_vertical,
                    });
                }
            }

            if draw_frameless_canvas_icon(
                ui,
                &t,
                CanvasActionIcon::FlipVertical,
                enabled,
                is_flip_v,
            )
            .on_hover_text(lang.t("Vertikal spiegeln", "Flip vertically"))
            .clicked()
            {
                if let Some(s) = active_slot.as_ref() {
                    self.run_cmd(ZineCommand::UpdateSlotCrop {
                        spread_index: self.active_spread,
                        slot_id: s.id,
                        fit: s.fit,
                        pan_x: s.pan_x,
                        pan_y: s.pan_y,
                        zoom: s.zoom,
                        rotation_quarter_turns: s.rotation_quarter_turns,
                        flip_horizontal: s.flip_horizontal,
                        flip_vertical: !s.flip_vertical,
                    });
                }
            }

            ui.separator();

            if draw_frameless_canvas_icon(ui, &t, CanvasActionIcon::RemoveFromSlot, enabled, false)
                .on_hover_text(lang.t(
                    "Bild aus diesem Rahmen entfernen (bleibt im Bilderpool)",
                    "Remove image from this slot (stays in the pool)",
                ))
                .clicked()
            {
                if let Some(s) = active_slot.as_ref() {
                    self.run_cmd(ZineCommand::AssignPhoto {
                        spread_index: self.active_spread,
                        slot_id: s.id,
                        asset_id: None,
                    });
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let fit = self.session.project.sheet_fit_report();
                if !fit.fits_on_sheet {
                    ui.label(
                        RichText::new(format!(
                            "⚠ {}: +{}×+{} mm",
                            lang.t("Zu groß für Bogen", "Exceeds sheet"),
                            fmt_mm(fit.missing_width_mm),
                            fmt_mm(fit.missing_height_mm)
                        ))
                        .small()
                        .color(t.danger),
                    );
                } else if self.canvas_mode == CanvasMode::SpreadEditor
                    && self.session.project.is_center_spread(self.active_spread)
                {
                    ui.label(
                        RichText::new(lang.t(
                            "★ Mittelblatt — Bund-überschreitende Layouts erlaubt",
                            "★ Center Spread — Gutter-crossing layouts allowed",
                        ))
                        .small()
                        .color(t.success),
                    );
                }
            });
        });
    }

    // -------------------------------------------------------------------------
    // Right Settings Dock with 3 Tabs: Format | Layout | Ausgabe
    // -------------------------------------------------------------------------

    fn draw_right_settings_panel(&mut self, ctx: &Context) {
        let t = self.tokens;
        let lang = self.lang;

        if self.right_dock_collapsed {
            let tip = lang.t(
                "Einstellungen ausklappen (F10)",
                "Expand print settings (F10)",
            );
            egui::SidePanel::right("right_dock_collapsed_strip")
                .exact_width(24.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(t.dock)
                        .inner_margin(egui::Margin::ZERO)
                        .stroke(Stroke::NONE),
                )
                .show(ctx, |ui| {
                    let full_r = ui.max_rect();
                    let resp = ui
                        .interact(
                            full_r,
                            egui::Id::new("right_dock_expand_btn"),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    if resp.hovered() {
                        ui.painter()
                            .rect_filled(full_r, CornerRadius::ZERO, t.hover);
                    }
                    ui.painter().vline(
                        full_r.min.x,
                        full_r.y_range(),
                        Stroke::new(1.0_f32, t.separator),
                    );
                    ui.painter().text(
                        Pos2::new(full_r.center().x, full_r.min.y + 18.0),
                        Align2::CENTER_TOP,
                        "◀\n\n⚙",
                        FontId::proportional(12.0),
                        if resp.hovered() { t.accent } else { t.text_dim },
                    );
                    if resp.clicked() {
                        self.right_dock_collapsed = false;
                    }
                });
            return;
        }

        egui::SidePanel::right("right_settings_panel")
            .default_width(340.0)
            .min_width(280.0)
            .max_width(480.0)
            .frame(
                egui::Frame::new()
                    .fill(t.dock)
                    .inner_margin(egui::Margin::same(10))
                    .stroke(Stroke::new(1.0_f32, t.separator)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Format,
                        RichText::new(lang.t("Format", "Format")).strong(),
                    );
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Layout,
                        RichText::new(lang.t("Layout", "Layout")).strong(),
                    );
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Output,
                        RichText::new(lang.t("Ausgabe", "Output")).strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_sized(
                                [22.0, 24.0],
                                egui::Button::new(RichText::new("▶").color(t.text_dim))
                                    .frame(false),
                            )
                            .on_hover_text(lang.t(
                                "Rechtes Dock an den Rand klappen (F10)",
                                "Collapse right dock (F10)",
                            ))
                            .clicked()
                        {
                            self.right_dock_collapsed = true;
                        }
                    });
                });
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| match self.settings_tab {
                    SettingsTab::Format => {
                        self.draw_dock_section(
                            ui,
                            "format",
                            lang.t(
                                "Papierformat & 3-Ebenen-Geometrie",
                                "Paper Format & 3-Layer Geometry",
                            ),
                            true,
                            false,
                            Self::ui_section_format,
                        );
                    }
                    SettingsTab::Layout => {
                        self.draw_dock_section(
                            ui,
                            "layout",
                            lang.t("Seite & Parametrisches Raster", "Page & Parametric Grid"),
                            true,
                            true,
                            Self::ui_section_layout,
                        );
                        self.draw_dock_section(
                            ui,
                            "slots",
                            lang.t("Rahmen & Text-Slots", "Slot & Text Slots"),
                            true,
                            false,
                            Self::ui_section_slots_and_text,
                        );
                    }
                    SettingsTab::Output => {
                        self.draw_dock_section(
                            ui,
                            "print",
                            lang.t(
                                "Drucker, Papierprofile & Manueller Duplex",
                                "Printer, Paper & Manual Duplex",
                            ),
                            true,
                            true,
                            Self::ui_section_print_and_duplex,
                        );
                        self.draw_dock_section(
                            ui,
                            "export_pdf",
                            lang.t(
                                "Export & Print-on-Demand (PDF)",
                                "Export & Print-on-Demand (PDF)",
                            ),
                            true,
                            false,
                            Self::ui_section_export_and_pdf,
                        );
                    }
                });
            });
    }

    fn draw_dock_section(
        &mut self,
        ui: &mut Ui,
        id_salt: &'static str,
        title: &str,
        default_open: bool,
        with_separator: bool,
        add_body: impl FnOnce(&mut Self, &mut Ui),
    ) {
        let t = self.tokens;
        ui.add_space(4.0);
        egui::CollapsingHeader::new(RichText::new(title).strong().color(t.text))
            .id_salt(("zine_dock_section", id_salt))
            .default_open(default_open)
            .show_unindented(ui, |ui| {
                ui.add_space(6.0);
                add_body(self, ui);
            });
        if with_separator {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
        } else {
            ui.add_space(6.0);
        }
    }

    fn ui_section_format(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let t = self.tokens;

        ui.horizontal(|ui| {
            ui.label(lang.t("Titel:", "Title:"));
            let mut title = self.session.project.title.clone();
            if ui.text_edit_singleline(&mut title).changed() {
                self.run_cmd(ZineCommand::SetTitle(title));
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            struct FormatPreset {
                label: &'static str,
                sheet: (f64, f64),
                trim: (f64, f64),
                bleed: f64,
            }
            let presets = [
                FormatPreset {
                    label: "140×140 / A4",
                    sheet: (297.0, 210.0),
                    trim: (140.0, 140.0),
                    bleed: 2.0,
                },
                FormatPreset {
                    label: "A5 / A4",
                    sheet: (297.0, 210.0),
                    trim: (148.0, 210.0),
                    bleed: 0.0,
                },
                FormatPreset {
                    label: "A4 / A3",
                    sheet: (420.0, 297.0),
                    trim: (210.0, 297.0),
                    bleed: 0.0,
                },
                FormatPreset {
                    label: "200×200 / A3+",
                    sheet: (483.0, 329.0),
                    trim: (200.0, 200.0),
                    bleed: 3.0,
                },
            ];
            let cur_g = self.session.project.geometry.clone();
            let mut matched_any = false;
            for p in &presets {
                let is_active = (cur_g.sheet_size.width_mm - p.sheet.0).abs() < 0.5
                    && (cur_g.sheet_size.height_mm - p.sheet.1).abs() < 0.5
                    && (cur_g.trim_size.width_mm - p.trim.0).abs() < 0.5
                    && (cur_g.trim_size.height_mm - p.trim.1).abs() < 0.5
                    && (cur_g.bleed_mm - p.bleed).abs() < 0.1;
                if is_active {
                    matched_any = true;
                }
                let btn = if is_active {
                    egui::Button::new(
                        RichText::new(p.label)
                            .small()
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(t.accent)
                } else {
                    egui::Button::new(RichText::new(p.label).small().color(t.text)).fill(t.field)
                };
                if ui.add(btn).clicked() {
                    if let Ok(g) = ZineGeometry::new(
                        SizeMm {
                            width_mm: p.sheet.0,
                            height_mm: p.sheet.1,
                        },
                        SizeMm {
                            width_mm: p.trim.0,
                            height_mm: p.trim.1,
                        },
                        p.bleed,
                        self.session.project.geometry.printer_margin_mm,
                    ) {
                        self.run_cmd(ZineCommand::SetGeometry(g));
                    }
                }
            }
            if !matched_any {
                ui.add_enabled(
                    false,
                    egui::Button::new(
                        RichText::new(lang.t("Benutzerdefiniert", "Custom"))
                            .small()
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(t.accent),
                );
            }
        });

        ui.add_space(4.0);
        let mut geom = self.session.project.geometry.clone();
        let mut changed = false;
        egui::Grid::new("geom_grid").num_columns(2).show(ui, |ui| {
            ui.label(lang.t("1. Druckbogen:", "1. Sheet:"));
            ui.horizontal(|ui| {
                changed |= add_length_drag(
                    ui,
                    &mut geom.sheet_size.width_mm,
                    100.0..=1000.0,
                    0.5,
                    "",
                    MM,
                )
                .changed();
                ui.label("×");
                changed |= add_length_drag(
                    ui,
                    &mut geom.sheet_size.height_mm,
                    100.0..=1000.0,
                    0.5,
                    "",
                    MM,
                )
                .changed();
            });
            ui.end_row();

            ui.label(lang.t("2. Endformat:", "2. Trim:"));
            ui.horizontal(|ui| {
                changed |=
                    add_length_drag(ui, &mut geom.trim_size.width_mm, 50.0..=500.0, 0.5, "", MM)
                        .changed();
                ui.label("×");
                changed |=
                    add_length_drag(ui, &mut geom.trim_size.height_mm, 50.0..=500.0, 0.5, "", MM)
                        .changed();
            });
            ui.end_row();

            ui.label(lang.t("3. Anschnitt:", "3. Bleed:"));
            changed |= add_length_drag(ui, &mut geom.bleed_mm, 0.0..=15.0, 0.25, "", MM).changed();
            ui.end_row();

            ui.label(lang.t("Drucker-Rand:", "Printer margin:"));
            changed |= add_length_drag(ui, &mut geom.printer_margin_mm, 0.0..=20.0, 0.25, "", MM)
                .changed();
            ui.end_row();
        });
        if changed {
            self.run_cmd(ZineCommand::SetGeometry(geom));
        }

        let fit = self.session.project.sheet_fit_report();
        ui.add_space(4.0);
        studio_card_frame(&t).show(ui, |ui| {
            if fit.fits_on_sheet {
                ui.label(
                    RichText::new(lang.t("✓ Passt auf Druckbogen", "✓ Fits on physical sheet"))
                        .color(t.success)
                        .strong(),
                );
                ui.label(
                    RichText::new(format!(
                        "{}: X = {} mm | Y = {} mm",
                        lang.t("Freier Rand", "Free margin"),
                        fmt_mm(fit.free_margin_x_mm),
                        fmt_mm(fit.free_margin_y_mm)
                    ))
                    .small()
                    .color(t.text_dim),
                );
            } else {
                ui.label(
                    RichText::new(format!(
                        "⚠ {}: B +{} mm, H +{} mm",
                        lang.t("Zu groß für Bogen", "Exceeds sheet"),
                        fmt_mm(fit.missing_width_mm),
                        fmt_mm(fit.missing_height_mm)
                    ))
                    .color(t.danger)
                    .strong(),
                );
            }
        });

        ui.add_space(4.0);
        let mut mark_mode = self.session.project.print_setup.mark_mode;
        ui.horizontal(|ui| {
            ui.label(lang.t("Marken:", "Marks:"));
            egui::ComboBox::from_id_salt("mark_mode_cb")
                .selected_text(format!("{mark_mode:?}"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut mark_mode,
                        MarkMode::CropAndFoldMarks,
                        lang.t("Schnitt- & Falzmarken", "Crop & Fold"),
                    );
                    ui.selectable_value(
                        &mut mark_mode,
                        MarkMode::FoldMarksOnly,
                        lang.t("Nur Falzmarken", "Fold Only"),
                    );
                    ui.selectable_value(&mut mark_mode, MarkMode::Off, lang.t("Aus", "Off"));
                });
        });
        if mark_mode != self.session.project.print_setup.mark_mode {
            self.run_cmd(ZineCommand::SetMarkMode(mark_mode));
        }

        let mut rule = self.session.project.gutter_rule;
        ui.horizontal(|ui| {
            ui.label(lang.t("Bund-Regel:", "Gutter rule:"));
            egui::ComboBox::from_id_salt("gutter_rule_cb")
                .selected_text(format!("{rule:?}"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut rule,
                        GutterRule::OnlyCenterSpread,
                        lang.t("Nur Mittelblatt", "Only Center"),
                    );
                    ui.selectable_value(
                        &mut rule,
                        GutterRule::AllSpreads,
                        lang.t("Alle Doppelseiten", "All Spreads"),
                    );
                    ui.selectable_value(
                        &mut rule,
                        GutterRule::Never,
                        lang.t("Nie über Bund", "Never"),
                    );
                });
        });
        if rule != self.session.project.gutter_rule {
            self.run_cmd(ZineCommand::SetGutterRule(rule));
        }
    }

    fn ui_section_layout(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.active_page_side,
                PageSide::Left,
                lang.t("Linke Seite", "Left Page"),
            );
            ui.selectable_value(
                &mut self.active_page_side,
                PageSide::Right,
                lang.t("Rechte Seite", "Right Page"),
            );
        });
        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            for tmpl in BuiltinTemplate::ALL {
                if tmpl.is_full_spread() {
                    let allowed = self.session.project.is_center_spread(self.active_spread)
                        || self.session.project.gutter_rule == GutterRule::AllSpreads;
                    if ui
                        .add_enabled(
                            allowed,
                            egui::Button::new(format!("↔ {}", tmpl.id())).small(),
                        )
                        .clicked()
                    {
                        self.run_cmd(ZineCommand::ApplySpreadTemplate {
                            spread_index: self.active_spread,
                            template: tmpl,
                        });
                    }
                } else if ui.small_button(tmpl.id()).clicked() {
                    self.run_cmd(ZineCommand::ApplyPageTemplate {
                        spread_index: self.active_spread,
                        side: self.active_page_side,
                        template: tmpl,
                    });
                    self.editing_text_slot = None;
                    self.selected_image_slot = None;
                }
            }
        });

        ui.add_space(6.0);
        let mut m = self.session.project.default_margins;
        let mut changed = false;
        egui::Grid::new("margins_grid")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(lang.t("Außenrand:", "Outer:"));
                changed |= add_length_slider(ui, &mut m.outer_mm, 0.0..=40.0, MM).changed();
                ui.end_row();
                ui.label(lang.t("Bundsteg:", "Gutter:"));
                changed |= add_length_slider(ui, &mut m.inner_gutter_mm, 0.0..=40.0, MM).changed();
                ui.end_row();
                ui.label(lang.t("Oben:", "Top:"));
                changed |= add_length_slider(ui, &mut m.top_mm, 0.0..=40.0, MM).changed();
                ui.end_row();
                ui.label(lang.t("Unten:", "Bottom:"));
                changed |= add_length_slider(ui, &mut m.bottom_mm, 0.0..=50.0, MM).changed();
                ui.end_row();
                ui.label(lang.t("Abstand:", "Gap:"));
                changed |= add_length_slider(ui, &mut m.cell_gap_mm, 0.0..=15.0, MM).changed();
                ui.end_row();
            });
        if changed {
            self.run_cmd(ZineCommand::SetDefaultMargins(m));
        }
    }

    fn ui_section_slots_and_text(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let t = self.tokens;

        ui.horizontal_wrapped(|ui| {
            let page_cols = self.session.project.page_grid_cols;
            let col_off = match self.active_page_side {
                PageSide::Left => 0,
                PageSide::Right => page_cols,
            };
            if ui
                .small_button(lang.t("➕ Bildrahmen", "➕ Image frame"))
                .clicked()
            {
                let grid =
                    GridRect::new(col_off + 2, 2, 8.min(page_cols.saturating_sub(2)).max(1), 8);
                self.run_cmd(ZineCommand::AddImageSlot {
                    spread_index: self.active_spread,
                    grid,
                });
                if let Some(id) = self
                    .session
                    .project
                    .spreads
                    .get(self.active_spread)
                    .and_then(|s| s.image_slots.last())
                    .map(|s| s.id)
                {
                    self.selected_image_slot = Some(id);
                    self.editing_text_slot = None;
                }
            }
            if ui
                .small_button(lang.t("➕ Textrahmen", "➕ Text frame"))
                .clicked()
            {
                let grid = GridRect::new(col_off + 1, 9, page_cols.saturating_sub(2).max(2), 2);
                self.run_cmd(ZineCommand::AddTextSlot {
                    spread_index: self.active_spread,
                    role: TextSlotRole::Caption,
                    grid,
                    text: lang.t("Neuer Text", "New text").to_string(),
                });
                if let Some(id) = self
                    .session
                    .project
                    .spreads
                    .get(self.active_spread)
                    .and_then(|s| s.text_slots.last())
                    .map(|s| s.id)
                {
                    self.editing_text_slot = Some(id);
                    self.selected_image_slot = None;
                }
            }
            let active_any = self.selected_image_slot.or(self.editing_text_slot);
            if ui
                .add_enabled(
                    active_any.is_some(),
                    egui::Button::new(lang.t("🗑 Rahmen löschen", "🗑 Delete frame")).small(),
                )
                .clicked()
            {
                if let Some(id) = active_any {
                    self.run_cmd(ZineCommand::RemoveSlot {
                        spread_index: self.active_spread,
                        slot_id: id,
                    });
                    if self.selected_image_slot == Some(id) {
                        self.selected_image_slot = None;
                    }
                    if self.editing_text_slot == Some(id) {
                        self.editing_text_slot = None;
                    }
                }
            }
        });
        ui.add_space(4.0);

        if let Some(slot_id) = self.selected_image_slot {
            if let Some(slot) = self
                .session
                .project
                .spreads
                .get(self.active_spread)
                .and_then(|s| s.find_image_slot(slot_id))
                .cloned()
            {
                let mut g = slot.grid;
                let max_cols = self.session.project.page_grid_cols.saturating_mul(2);
                let max_rows = self.session.project.page_grid_rows;
                let mut g_changed = false;
                egui::Grid::new("slot_grid_edit")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Col / Span:");
                        ui.horizontal(|ui| {
                            g_changed |= ui
                                .add(
                                    egui::DragValue::new(&mut g.col)
                                        .range(0..=max_cols.saturating_sub(1)),
                                )
                                .changed();
                            g_changed |= ui
                                .add(egui::DragValue::new(&mut g.col_span).range(1..=max_cols))
                                .changed();
                        });
                        ui.end_row();
                        ui.label("Row / Span:");
                        ui.horizontal(|ui| {
                            g_changed |= ui
                                .add(
                                    egui::DragValue::new(&mut g.row)
                                        .range(0..=max_rows.saturating_sub(1)),
                                )
                                .changed();
                            g_changed |= ui
                                .add(egui::DragValue::new(&mut g.row_span).range(1..=max_rows))
                                .changed();
                        });
                        ui.end_row();
                    });
                if g_changed {
                    self.run_cmd(ZineCommand::ResizeImageSlot {
                        spread_index: self.active_spread,
                        slot_id,
                        new_grid: GridRect::new(g.col, g.row, g.col_span, g.row_span),
                    });
                }

                let mut zoom = slot.zoom;
                let mut pan_x = slot.pan_x;
                let mut pan_y = slot.pan_y;
                let mut crop_changed = false;
                crop_changed |= ui
                    .add(locale_slider(&mut zoom, 1.0..=4.0).text("Zoom"))
                    .changed();
                crop_changed |= ui
                    .add(locale_slider(&mut pan_x, -1.0..=1.0).text("Pan X"))
                    .changed();
                crop_changed |= ui
                    .add(locale_slider(&mut pan_y, -1.0..=1.0).text("Pan Y"))
                    .changed();
                if crop_changed {
                    self.run_cmd(ZineCommand::UpdateSlotCrop {
                        spread_index: self.active_spread,
                        slot_id,
                        fit: slot.fit,
                        pan_x,
                        pan_y,
                        zoom,
                        rotation_quarter_turns: slot.rotation_quarter_turns,
                        flip_horizontal: slot.flip_horizontal,
                        flip_vertical: slot.flip_vertical,
                    });
                }
            }
        } else {
            ui.label(
                RichText::new(lang.t(
                    "Bildrahmen auf dem Canvas anklicken.",
                    "Click an image slot on canvas.",
                ))
                .small()
                .color(t.text_dim),
            );
        }

        let text_slots = self
            .session
            .project
            .spreads
            .get(self.active_spread)
            .map(|s| s.text_slots.clone())
            .unwrap_or_default();

        if !text_slots.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(lang.t(
                    "Text-Slots (Klick auf violetten T-Rahmen bearbeitet direkt)",
                    "Text Slots (click violet T-frame to edit directly)",
                ))
                .small()
                .color(TEXT_FRAME_COLOR),
            );
            for ts in text_slots {
                studio_card_frame(&t).show(ui, |ui| {
                    let mut visible = ts.visible;
                    let mut text = ts.text.clone();
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        changed |= ui
                            .checkbox(&mut visible, format!("T {:?}", ts.role))
                            .changed();
                        if visible
                            && ui
                                .small_button(lang.t("Auf Seite bearbeiten", "Edit on page"))
                                .clicked()
                        {
                            self.editing_text_slot = Some(ts.id);
                            self.selected_image_slot = None;
                        }
                    });
                    if visible {
                        changed |= ui.text_edit_multiline(&mut text).changed();
                    }
                    if changed {
                        self.run_cmd(ZineCommand::UpdateTextSlot {
                            spread_index: self.active_spread,
                            slot_id: ts.id,
                            text,
                            visible,
                        });
                    }
                });
            }
        }
    }

    fn ui_section_print_and_duplex(&mut self, ui: &mut Ui) {
        let lang = self.lang;

        let printers: Vec<String> = self
            .session
            .printers
            .iter()
            .map(|p| p.queue_name.clone())
            .collect();
        let mut inner = self.session.project.print_setup.inner_paper.clone();
        let mut inner_changed = false;

        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("printer_select_cb")
                .selected_text(if inner.queue_name.is_empty() {
                    lang.t("(Drucker wählen)", "(Select printer)")
                } else {
                    inner.queue_name.as_str()
                })
                .show_ui(ui, |ui| {
                    for q in &printers {
                        inner_changed |= ui
                            .selectable_value(&mut inner.queue_name, q.clone(), q)
                            .changed();
                    }
                });
            if ui.small_button("↻").clicked() {
                self.session.refresh_printers();
            }
        });

        ui.horizontal(|ui| {
            ui.label(lang.t("Inhalt ICC:", "Inner ICC:"));
            let label = inner
                .icc_profile_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| lang.t("Keins (Treiber)", "None (Driver)").to_string());
            if ui.small_button(label).clicked() {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("ICC Profile", &["icc", "icm"])
                    .pick_file()
                {
                    inner.icc_profile_path = Some(p);
                    inner_changed = true;
                }
            }
        });

        egui::ComboBox::from_label("Intent")
            .selected_text(format!("{:?}", inner.rendering_intent))
            .show_ui(ui, |ui| {
                for intent in RenderingIntent::ALL {
                    inner_changed |= ui
                        .selectable_value(
                            &mut inner.rendering_intent,
                            intent,
                            format!("{intent:?}"),
                        )
                        .changed();
                }
            });

        if inner_changed {
            self.run_cmd(ZineCommand::SetInnerPaper(inner.clone()));
        }

        let mut has_cover = self.session.project.print_setup.cover_paper.is_some();
        if ui
            .checkbox(
                &mut has_cover,
                lang.t(
                    "Separates Umschlagpapier / ICC",
                    "Separate Cover Paper / ICC",
                ),
            )
            .changed()
        {
            let next_cover = if has_cover {
                Some(PaperProfile {
                    name: String::from("Cover Fine Art"),
                    ..inner.clone()
                })
            } else {
                None
            };
            self.run_cmd(ZineCommand::SetCoverPaper(next_cover));
        }

        if let Some(mut cov) = self.session.project.print_setup.cover_paper.clone() {
            let mut cov_changed = false;
            ui.horizontal(|ui| {
                ui.label(lang.t("Umschlag ICC:", "Cover ICC:"));
                let label = cov
                    .icc_profile_path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| lang.t("Profil wählen…", "Pick ICC…").to_string());
                if ui.small_button(label).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("ICC Profile", &["icc", "icm"])
                        .pick_file()
                    {
                        cov.icc_profile_path = Some(p);
                        cov_changed = true;
                    }
                }
            });
            if cov_changed {
                self.run_cmd(ZineCommand::SetCoverPaper(Some(cov)));
            }
        }

        ui.add_space(6.0);
        let (mut dx, mut dy) = self.session.project.print_setup.duplex_offset_mm;
        let mut off_changed = false;
        ui.horizontal(|ui| {
            ui.label(lang.t("Duplex-Versatz:", "Duplex offset:"));
            off_changed |= add_length_drag(ui, &mut dx, -10.0..=10.0, 0.1, "X ", MM).changed();
            off_changed |= add_length_drag(ui, &mut dy, -10.0..=10.0, 0.1, "Y ", MM).changed();
        });
        if off_changed {
            self.run_cmd(ZineCommand::SetDuplexOffset {
                dx_mm: dx,
                dy_mm: dy,
            });
        }

        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.session.project.print_setup.duplex_flip,
                DuplexFlip::ShortEdge,
                lang.t("Kurze Kante", "Short Edge"),
            );
            ui.selectable_value(
                &mut self.session.project.print_setup.duplex_flip,
                DuplexFlip::LongEdge,
                lang.t("Lange Kante (180°)", "Long Edge (180°)"),
            );
        });
        ui.checkbox(
            &mut self.session.project.print_setup.reverse_back_pass_order,
            lang.t("Rückseiten-Stapel umkehren", "Reverse back pass order"),
        );

        ui.add_space(4.0);
        if let Ok(passes) = build_print_passes(&self.session.project) {
            for pass in passes {
                let label = match pass.kind {
                    PrintPassKind::CoverFront => {
                        lang.t("1. Umschlag Vorderseite drucken", "1. Print Cover Front")
                    }
                    PrintPassKind::CoverBack => {
                        lang.t("2. Umschlag Rückseite drucken", "2. Print Cover Back")
                    }
                    PrintPassKind::InnerFronts => {
                        lang.t("3. Inhalt Vorderseiten drucken", "3. Print Inner Fronts")
                    }
                    PrintPassKind::InnerBacks => {
                        lang.t("4. Inhalt Rückseiten drucken", "4. Print Inner Backs")
                    }
                };
                if ui
                    .button(format!("{label} ({})", pass.sheet_sides.len()))
                    .clicked()
                {
                    let _ = self.session.execute_print_pass(pass.kind, false);
                }
            }
        }
    }

    fn ui_section_export_and_pdf(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let t = self.tokens;

        if ui
            .button(lang.t(
                "💾 Alle Druckbögen als PNG exportieren…",
                "💾 Export all print sheets as PNG…",
            ))
            .clicked()
        {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                let _ = self.session.render_all_sheets_to_dir(&dir, 360);
            }
        }

        if ui
            .button(lang.t(
                "🎯 Duplex-Kalibrierungsblatt exportieren…",
                "🎯 Export duplex calibration sheet…",
            ))
            .clicked()
        {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                let _ = self.session.export_duplex_calibration_sheets(&dir, 360);
            }
        }

        ui.add_space(6.0);
        studio_card_frame(&t).show(ui, |ui| {
            ui.label(
                RichText::new(lang.t("Print-on-Demand PDF-Export", "Print-on-Demand PDF Export"))
                    .strong()
                    .color(t.text),
            );
            ui.label(
                RichText::new(lang.t(
                    "Einzelseiten-Export im Endformat + Beschnitt (Phase 3 — vorbereitet durch 3-Ebenen-Geometrie).",
                    "Single-page export in Trim Size + Bleed (Phase 3 — prepared by 3-layer geometry).",
                ))
                .small()
                .color(t.text_dim),
            );
            ui.add_enabled(
                false,
                egui::Button::new(lang.t("📄 PDF für Druckerei exportieren… (Phase 3)", "📄 Export POD PDF… (Phase 3)")),
            );
        });
    }

    fn draw_about_modal(&mut self, ctx: &Context) {
        let lang = self.lang;
        egui::Window::new(lang.t("Über LumaZine", "About LumaZine"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.heading("LumaZine v0.1.0");
                ui.label(lang.t(
                    "Fine-Art Photo Zine & Saddle-Stitch Booklet Studio für Linux.",
                    "Fine-Art Photo Zine & Saddle-Stitch Booklet Studio for Linux.",
                ));
                ui.label(lang.t(
                    "Durchgängige 16-Bit-Pipeline (LittleCMS 2, CUPS) — geteilt mit LumaPrint.",
                    "End-to-end 16-bit pipeline (LittleCMS 2, CUPS) — shared with LumaPrint.",
                ));
                ui.add_space(8.0);
                if ui.button(lang.t("Schließen", "Close")).clicked() {
                    self.show_about_modal = false;
                }
            });
    }
}

impl eframe::App for LumaZineApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.render_ui(ctx);
    }
}

// =============================================================================
// LumaPrint-matched Visual Helpers
// =============================================================================

fn studio_card_frame(t: &Tokens) -> egui::Frame {
    egui::Frame::new()
        .fill(t.card)
        .stroke(Stroke::new(1.0_f32, t.card_border))
        .corner_radius(CornerRadius::same(t.radius))
        .inner_margin(egui::Margin::same(8))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CanvasActionIcon {
    FitSlot,
    FillSlot,
    RotateLeft,
    RotateRight,
    FlipHorizontal,
    FlipVertical,
    RemoveFromSlot,
}

/// Paints a 32×32 frameless vector action icon ported 1:1 from `LumaPrint` for the top canvas action strip.
fn draw_frameless_canvas_icon(
    ui: &mut Ui,
    tokens: &Tokens,
    icon: CanvasActionIcon,
    enabled: bool,
    active: bool,
) -> egui::Response {
    let size = Vec2::new(32.0, 32.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };

    let fg = if !enabled {
        tokens.text_faint.gamma_multiply(0.55)
    } else if icon == CanvasActionIcon::RemoveFromSlot && resp.hovered() {
        Color32::from_rgb(255, 95, 95)
    } else if resp.is_pointer_button_down_on() {
        Color32::WHITE
    } else if resp.hovered() {
        Color32::from_rgb(110, 205, 255)
    } else if active {
        tokens.accent
    } else {
        tokens.text
    };

    let p = ui.painter();
    let c = rect.center();
    let stroke = Stroke::new(1.85_f32, fg);

    if active && enabled {
        p.line_segment(
            [
                Pos2::new(rect.min.x + 6.0, rect.max.y - 2.0),
                Pos2::new(rect.max.x - 6.0, rect.max.y - 2.0),
            ],
            Stroke::new(2.0_f32, tokens.accent),
        );
    }

    match icon {
        CanvasActionIcon::FitSlot => {
            let outer = Rect::from_center_size(c, Vec2::new(20.0, 15.0));
            let inner = Rect::from_center_size(c, Vec2::new(11.0, 11.0));
            p.rect_stroke(outer, CornerRadius::same(2), stroke, StrokeKind::Middle);
            p.rect_filled(inner, CornerRadius::same(1), fg.gamma_multiply(0.28));
            p.rect_stroke(inner, CornerRadius::same(1), stroke, StrokeKind::Middle);
        }
        CanvasActionIcon::FillSlot => {
            let outer = Rect::from_center_size(c, Vec2::new(20.0, 15.0));
            p.rect_filled(outer, CornerRadius::same(2), fg.gamma_multiply(0.28));
            p.rect_stroke(outer, CornerRadius::same(2), stroke, StrokeKind::Middle);
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let tip = Pos2::new(c.x + sx * 6.8, c.y + sy * 4.6);
                p.line_segment([Pos2::new(c.x + sx * 2.2, c.y + sy * 1.4), tip], stroke);
                p.line_segment([tip, Pos2::new(tip.x - sx * 3.0, tip.y)], stroke);
                p.line_segment([tip, Pos2::new(tip.x, tip.y - sy * 3.0)], stroke);
            }
        }
        CanvasActionIcon::RotateLeft => {
            let r = 7.8_f32;
            let pts = [
                Pos2::new(c.x + r * 0.86, c.y - r * 0.50),
                Pos2::new(c.x + r * 1.00, c.y),
                Pos2::new(c.x + r * 0.71, c.y + r * 0.71),
                Pos2::new(c.x, c.y + r * 1.00),
                Pos2::new(c.x - r * 0.71, c.y + r * 0.71),
                Pos2::new(c.x - r * 1.00, c.y),
                Pos2::new(c.x - r * 0.65, c.y - r * 0.75),
                Pos2::new(c.x, c.y - r * 0.95),
            ];
            for seg in pts.windows(2) {
                p.line_segment([seg[0], seg[1]], stroke);
            }
            let tip = Pos2::new(c.x - r * 0.65, c.y - r * 0.75);
            p.line_segment([tip, Pos2::new(tip.x + 4.5, tip.y - 1.2)], stroke);
            p.line_segment([tip, Pos2::new(tip.x + 0.8, tip.y + 4.5)], stroke);
        }
        CanvasActionIcon::RotateRight => {
            let r = 7.8_f32;
            let pts = [
                Pos2::new(c.x - r * 0.86, c.y - r * 0.50),
                Pos2::new(c.x - r * 1.00, c.y),
                Pos2::new(c.x - r * 0.71, c.y + r * 0.71),
                Pos2::new(c.x, c.y + r * 1.00),
                Pos2::new(c.x + r * 0.71, c.y + r * 0.71),
                Pos2::new(c.x + r * 1.00, c.y),
                Pos2::new(c.x + r * 0.65, c.y - r * 0.75),
                Pos2::new(c.x, c.y - r * 0.95),
            ];
            for seg in pts.windows(2) {
                p.line_segment([seg[0], seg[1]], stroke);
            }
            let tip = Pos2::new(c.x + r * 0.65, c.y - r * 0.75);
            p.line_segment([tip, Pos2::new(tip.x - 4.5, tip.y - 1.2)], stroke);
            p.line_segment([tip, Pos2::new(tip.x - 0.8, tip.y + 4.5)], stroke);
        }
        CanvasActionIcon::FlipHorizontal => {
            p.line_segment(
                [Pos2::new(c.x, c.y - 8.5), Pos2::new(c.x, c.y + 8.5)],
                Stroke::new(1.3_f32, fg.gamma_multiply(0.75)),
            );
            let l_a = Pos2::new(c.x - 2.5, c.y - 6.0);
            let l_b = Pos2::new(c.x - 9.0, c.y);
            let l_c = Pos2::new(c.x - 2.5, c.y + 6.0);
            p.line_segment([l_a, l_b], stroke);
            p.line_segment([l_b, l_c], stroke);
            p.line_segment([l_c, l_a], stroke);

            let r_a = Pos2::new(c.x + 2.5, c.y - 6.0);
            let r_b = Pos2::new(c.x + 9.0, c.y);
            let r_c = Pos2::new(c.x + 2.5, c.y + 6.0);
            p.add(egui::Shape::convex_polygon(
                vec![r_a, r_b, r_c],
                fg.gamma_multiply(0.35),
                stroke,
            ));
        }
        CanvasActionIcon::FlipVertical => {
            p.line_segment(
                [Pos2::new(c.x - 8.5, c.y), Pos2::new(c.x + 8.5, c.y)],
                Stroke::new(1.3_f32, fg.gamma_multiply(0.75)),
            );
            let t_a = Pos2::new(c.x - 6.0, c.y - 2.5);
            let t_b = Pos2::new(c.x, c.y - 9.0);
            let t_c = Pos2::new(c.x + 6.0, c.y - 2.5);
            p.line_segment([t_a, t_b], stroke);
            p.line_segment([t_b, t_c], stroke);
            p.line_segment([t_c, t_a], stroke);

            let b_a = Pos2::new(c.x - 6.0, c.y + 2.5);
            let b_b = Pos2::new(c.x, c.y + 9.0);
            let b_c = Pos2::new(c.x + 6.0, c.y + 2.5);
            p.add(egui::Shape::convex_polygon(
                vec![b_a, b_b, b_c],
                fg.gamma_multiply(0.35),
                stroke,
            ));
        }
        CanvasActionIcon::RemoveFromSlot => {
            let box_r = Rect::from_center_size(c, Vec2::new(16.0, 16.0));
            p.rect_stroke(box_r, CornerRadius::same(2), stroke, StrokeKind::Middle);
            p.line_segment(
                [
                    Pos2::new(c.x - 4.2, c.y - 4.2),
                    Pos2::new(c.x + 4.2, c.y + 4.2),
                ],
                stroke,
            );
            p.line_segment(
                [
                    Pos2::new(c.x + 4.2, c.y - 4.2),
                    Pos2::new(c.x - 4.2, c.y + 4.2),
                ],
                stroke,
            );
        }
    }

    resp
}

fn draw_undo_redo_button(
    ui: &mut Ui,
    tokens: &Tokens,
    is_undo: bool,
    enabled: bool,
) -> egui::Response {
    let size = Vec2::new(28.0, 24.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);

    let bg = if !enabled {
        tokens.field.gamma_multiply(0.45)
    } else if resp.is_pointer_button_down_on() {
        tokens.accent.gamma_multiply(0.35)
    } else if resp.hovered() {
        tokens.hover
    } else {
        tokens.field
    };
    let border_col = if enabled && resp.hovered() {
        tokens.accent
    } else {
        tokens.field_border
    };
    let fg = if enabled {
        tokens.text
    } else {
        tokens.text_faint
    };

    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, border_col),
        StrokeKind::Middle,
    );

    let c = rect.center();
    let stroke = Stroke::new(1.7_f32, fg);
    let dir: f32 = if is_undo { -1.0 } else { 1.0 };
    let p_tip = Pos2::new(c.x + dir * 5.0, c.y - 2.0);
    let shaft_pts = if is_undo {
        [
            Pos2::new(c.x - 2.0, c.y + 4.5),
            Pos2::new(c.x + 4.5, c.y + 4.5),
            Pos2::new(c.x + 6.0, c.y + 3.0),
            Pos2::new(c.x + 6.0, c.y - 0.5),
            Pos2::new(c.x + 4.5, c.y - 2.0),
            Pos2::new(c.x - 5.0, c.y - 2.0),
        ]
    } else {
        [
            Pos2::new(c.x + 2.0, c.y + 4.5),
            Pos2::new(c.x - 4.5, c.y + 4.5),
            Pos2::new(c.x - 6.0, c.y + 3.0),
            Pos2::new(c.x - 6.0, c.y - 0.5),
            Pos2::new(c.x - 4.5, c.y - 2.0),
            Pos2::new(c.x + 5.0, c.y - 2.0),
        ]
    };
    for seg in shaft_pts.windows(2) {
        p.line_segment([seg[0], seg[1]], stroke);
    }
    p.line_segment(
        [p_tip, Pos2::new(p_tip.x - dir * 3.6, p_tip.y - 3.2)],
        stroke,
    );
    p.line_segment(
        [p_tip, Pos2::new(p_tip.x - dir * 3.6, p_tip.y + 3.2)],
        stroke,
    );

    resp
}

fn draw_grid_toolbar_button(ui: &mut Ui, tokens: &Tokens, active: bool) -> egui::Response {
    let size = Vec2::new(28.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if active {
        tokens.accent.gamma_multiply(0.24)
    } else if resp.hovered() {
        tokens.hover
    } else {
        tokens.field
    };
    let border = if active || resp.hovered() {
        tokens.accent
    } else {
        tokens.field_border
    };
    let fg = if active {
        tokens.accent
    } else {
        tokens.text_dim
    };

    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, border),
        StrokeKind::Middle,
    );
    let inner = rect.shrink2(Vec2::new(6.0, 5.0));
    let st = Stroke::new(1.1_f32, fg);
    p.rect_stroke(inner, CornerRadius::ZERO, st, StrokeKind::Middle);
    for frac in [1.0_f32 / 3.0, 2.0_f32 / 3.0] {
        let x = inner.left() + inner.width() * frac;
        p.line_segment(
            [Pos2::new(x, inner.top()), Pos2::new(x, inner.bottom())],
            st,
        );
        let y = inner.top() + inner.height() * frac;
        p.line_segment(
            [Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)],
            st,
        );
    }
    resp
}

fn draw_spread_grid_overlay(
    painter: &egui::Painter,
    canvas_rect: Rect,
    scale: f32,
    project: &ZineProject,
    spread_index: usize,
    style: GridViewStyle,
    t: &Tokens,
) {
    let margins = project.effective_margins(spread_index);
    let cols = project.page_grid_cols.max(1);
    let rows = project.page_grid_rows.max(1);

    let cell_screen = |c: u8, r: u8| -> Rect {
        let cell_mm = project_grid_rect_mm(
            GridRect::new(c, r, 1, 1),
            BleedEdges::NONE,
            &project.geometry,
            margins,
            cols,
            rows,
        );
        Rect::from_min_size(
            Pos2::new(
                canvas_rect.left() + (cell_mm.x_mm as f32) * scale,
                canvas_rect.top() + (cell_mm.y_mm as f32) * scale,
            ),
            Vec2::new(
                (cell_mm.width_mm as f32) * scale,
                (cell_mm.height_mm as f32) * scale,
            ),
        )
    };

    match style {
        GridViewStyle::Blocks => {
            let line_col = t.accent.gamma_multiply(0.32);
            let st = Stroke::new(0.8_f32, line_col);
            for page_idx in 0..2u8 {
                let c_off = page_idx.saturating_mul(cols);
                for c in 0..cols {
                    for r in 0..rows {
                        painter.rect_stroke(
                            cell_screen(c_off + c, r),
                            CornerRadius::ZERO,
                            st,
                            StrokeKind::Inside,
                        );
                    }
                }
            }
        }
        GridViewStyle::DashedLines => {
            // Classic Scribus / InDesign dashed guide lines across each page's content box
            let guide_col = t.accent.gamma_multiply(0.48);
            let st = Stroke::new(0.85_f32, guide_col);
            for page_idx in 0..2u8 {
                let c_off = page_idx.saturating_mul(cols);
                let first = cell_screen(c_off, 0);
                let last = cell_screen(c_off + cols - 1, rows - 1);
                let page_box = Rect::from_min_max(first.min, last.max);

                // Vertical dashed guide lines (deduplicated when cell_gap_mm == 0)
                let mut prev_x: Option<f32> = None;
                for c in 0..cols {
                    let cr = cell_screen(c_off + c, 0);
                    for x in [cr.left(), cr.right()] {
                        if prev_x.is_none_or(|px| (x - px).abs() > 0.5) {
                            draw_dashed_line(
                                painter,
                                Pos2::new(x, page_box.top()),
                                Pos2::new(x, page_box.bottom()),
                                4.0,
                                3.0,
                                st,
                            );
                            prev_x = Some(x);
                        }
                    }
                }

                // Horizontal dashed guide lines (deduplicated when cell_gap_mm == 0)
                let mut prev_y: Option<f32> = None;
                for r in 0..rows {
                    let rr = cell_screen(c_off, r);
                    for y in [rr.top(), rr.bottom()] {
                        if prev_y.is_none_or(|py| (y - py).abs() > 0.5) {
                            draw_dashed_line(
                                painter,
                                Pos2::new(page_box.left(), y),
                                Pos2::new(page_box.right(), y),
                                4.0,
                                3.0,
                                st,
                            );
                            prev_y = Some(y);
                        }
                    }
                }
            }
        }
    }
}

fn draw_slot_guides_toolbar_button(ui: &mut Ui, tokens: &Tokens, active: bool) -> egui::Response {
    let size = Vec2::new(28.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if active {
        tokens.accent.gamma_multiply(0.24)
    } else if resp.hovered() {
        tokens.hover
    } else {
        tokens.field
    };
    let border = if active || resp.hovered() {
        tokens.accent
    } else {
        tokens.field_border
    };
    let fg = if active {
        tokens.accent
    } else {
        tokens.text_dim
    };

    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, border),
        StrokeKind::Middle,
    );
    let inner = rect.shrink2(Vec2::new(6.0, 5.0));
    draw_dashed_rect(p, inner, 3.0, 2.0, Stroke::new(1.3_f32, fg));
    resp
}

fn draw_rulers_toolbar_button(ui: &mut Ui, tokens: &Tokens, active: bool) -> egui::Response {
    let size = Vec2::new(28.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if active {
        tokens.accent.gamma_multiply(0.24)
    } else if resp.hovered() {
        tokens.hover
    } else {
        tokens.field
    };
    let border = if active || resp.hovered() {
        tokens.accent
    } else {
        tokens.field_border
    };
    let fg = if active {
        tokens.accent
    } else {
        tokens.text_dim
    };

    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, border),
        StrokeKind::Middle,
    );
    let inner = rect.shrink2(Vec2::new(5.0, 5.0));
    let st = Stroke::new(1.3_f32, fg);
    p.line_segment([inner.left_top(), inner.right_top()], st);
    p.line_segment([inner.left_top(), inner.left_bottom()], st);
    for step in [0.25_f32, 0.5, 0.75] {
        let x = inner.left() + inner.width() * step;
        p.line_segment(
            [Pos2::new(x, inner.top()), Pos2::new(x, inner.top() + 3.5)],
            st,
        );
        let y = inner.top() + inner.height() * step;
        p.line_segment(
            [Pos2::new(inner.left(), y), Pos2::new(inner.left() + 3.5, y)],
            st,
        );
    }
    resp
}

fn draw_dashed_line(
    painter: &egui::Painter,
    a: Pos2,
    b: Pos2,
    dash: f32,
    gap: f32,
    stroke: Stroke,
) {
    let diff = b - a;
    let len = diff.length();
    if len < 0.5 {
        return;
    }
    let dir = diff / len;
    let mut dist = 0.0_f32;
    let step = (dash + gap).max(1.0);
    while dist < len {
        let end = (dist + dash).min(len);
        painter.line_segment([a + dir * dist, a + dir * end], stroke);
        dist += step;
    }
}

fn draw_dashed_rect(painter: &egui::Painter, rect: Rect, dash: f32, gap: f32, stroke: Stroke) {
    draw_dashed_line(
        painter,
        rect.left_top(),
        rect.right_top(),
        dash,
        gap,
        stroke,
    );
    draw_dashed_line(
        painter,
        rect.right_top(),
        rect.right_bottom(),
        dash,
        gap,
        stroke,
    );
    draw_dashed_line(
        painter,
        rect.right_bottom(),
        rect.left_bottom(),
        dash,
        gap,
        stroke,
    );
    draw_dashed_line(
        painter,
        rect.left_bottom(),
        rect.left_top(),
        dash,
        gap,
        stroke,
    );
}

fn draw_mm_rulers(
    painter: &egui::Painter,
    panel_rect: Rect,
    canvas_rect: Rect,
    phys_w_mm: f32,
    phys_h_mm: f32,
    scale: f32,
    t: &Tokens,
) {
    let r_h = 20.0;
    let top_bar = Rect::from_min_max(
        Pos2::new(panel_rect.left() + r_h, panel_rect.top()),
        Pos2::new(panel_rect.right(), panel_rect.top() + r_h),
    );
    let left_bar = Rect::from_min_max(
        Pos2::new(panel_rect.left(), panel_rect.top() + r_h),
        Pos2::new(panel_rect.left() + r_h, panel_rect.bottom()),
    );
    painter.rect_filled(top_bar, CornerRadius::ZERO, t.chrome);
    painter.rect_filled(left_bar, CornerRadius::ZERO, t.chrome);

    let tick_stroke = Stroke::new(1.0_f32, t.text_dim);
    let step_mm = if scale >= 2.0 { 10.0 } else { 20.0 };
    let mut mm = 0.0_f32;
    while mm <= phys_w_mm + 0.1 {
        let x = canvas_rect.left() + mm * scale;
        if x >= top_bar.left() && x <= top_bar.right() {
            painter.line_segment(
                [
                    Pos2::new(x, top_bar.bottom() - 6.0),
                    Pos2::new(x, top_bar.bottom()),
                ],
                tick_stroke,
            );
            if (mm as i32) % 20 == 0 {
                painter.text(
                    Pos2::new(x + 2.0, top_bar.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{:.0}", mm),
                    FontId::proportional(9.5),
                    t.text_dim,
                );
            }
        }
        mm += step_mm;
    }

    let mut my = 0.0_f32;
    while my <= phys_h_mm + 0.1 {
        let y = canvas_rect.top() + my * scale;
        if y >= left_bar.top() && y <= left_bar.bottom() {
            painter.line_segment(
                [
                    Pos2::new(left_bar.right() - 6.0, y),
                    Pos2::new(left_bar.right(), y),
                ],
                tick_stroke,
            );
        }
        my += step_mm;
    }
}

fn fit_aspect(w: f32, h: f32, max_w: f32, max_h: f32) -> Vec2 {
    if w <= 0.0 || h <= 0.0 {
        return Vec2::new(max_w, max_h);
    }
    let s = (max_w / w).min(max_h / h);
    Vec2::new((w * s).max(1.0), (h * s).max(1.0))
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn build_starter_project() -> ZineProject {
    let geom = ZineGeometry::default();
    let mut proj = ZineProject::new("Fine Art Zine", geom, 12).unwrap_or_else(|_| ZineProject {
        schema_version: lumazine_doc::ZINE_SCHEMA_VERSION,
        title: String::from("Fine Art Zine"),
        author: String::new(),
        geometry: ZineGeometry::default(),
        page_count: 4,
        page_grid_cols: lumazine_doc::DEFAULT_PAGE_GRID_COLS,
        page_grid_rows: lumazine_doc::DEFAULT_PAGE_GRID_ROWS,
        default_margins: lumazine_doc::PageMarginsMm::default(),
        default_image_fit: ImageFit::default(),
        gutter_rule: GutterRule::OnlyCenterSpread,
        spreads: vec![
            lumazine_doc::Spread::empty(4, 1),
            lumazine_doc::Spread::empty(2, 3),
        ],
        next_slot_id: 1,
        photo_pool: lumazine_doc::PhotoPool::default(),
        print_setup: lumazine_doc::PrintSetup::default(),
    });
    let _ = lumazine_grid::apply_page_template(
        &mut proj,
        0,
        PageSide::Right,
        BuiltinTemplate::CoverClassicTitle,
    );
    let _ = lumazine_grid::apply_page_template(
        &mut proj,
        0,
        PageSide::Left,
        BuiltinTemplate::ColophonPage,
    );
    for idx in 1..proj.spreads.len() {
        let _ = lumazine_grid::apply_page_template(
            &mut proj,
            idx,
            PageSide::Left,
            BuiltinTemplate::SingleClassic,
        );
        let _ = lumazine_grid::apply_page_template(
            &mut proj,
            idx,
            PageSide::Right,
            BuiltinTemplate::SingleClassic,
        );
    }
    proj
}

fn buffer16_to_color_image(buf: &ImageBuffer16) -> ColorImage {
    let rgb8 = buf.to_rgb8_vec();
    ColorImage::from_rgb([buf.width as usize, buf.height as usize], &rgb8)
}

/// Computes the `✥` move-handle pill rect placed cleanly clear of the top-center `N` resize handle.
fn move_handle_rect(r_scr: Rect, canvas_rect: Rect) -> Rect {
    let y = if r_scr.top() - canvas_rect.top() >= 28.0 {
        r_scr.top() - 21.0
    } else {
        (r_scr.top() + 21.0).min(r_scr.center().y)
    };
    Rect::from_center_size(Pos2::new(r_scr.center().x, y), Vec2::new(26.0, 17.0))
}

/// Paints the `✥` move-handle pill with hover enlargement & contrast highlight.
/// Move grip above a selected frame, styled like the resize handles.
fn draw_move_handle(p: &egui::Painter, mv_rect: Rect, hover_pos: Option<Pos2>) {
    let is_hovered = hover_pos.is_some_and(|h| mv_rect.expand(6.0).contains(h));
    let draw_r = if is_hovered {
        mv_rect.expand(1.5)
    } else {
        mv_rect
    };
    let (fill, rim) = if is_hovered {
        (SELECTION_COLOR, SELECTION_HANDLE_FILL)
    } else {
        (SELECTION_HANDLE_FILL, SELECTION_COLOR)
    };
    p.rect_filled(draw_r, CornerRadius::same(4), fill);
    p.rect_stroke(
        draw_r,
        CornerRadius::same(4),
        Stroke::new(1.6_f32, rim),
        StrokeKind::Middle,
    );
    p.text(
        draw_r.center(),
        Align2::CENTER_CENTER,
        "✥",
        FontId::proportional(11.0),
        rim,
    );
}

/// Computes the snapped target `GridRect` during an interactive 8-handle resize.
/// When gutter-crossing is forbidden, only the horizontal edge is clamped at the spine so
/// vertical resizing never stalls when dragging diagonally across the fold.
fn compute_grid_resize_candidate(
    orig: GridRect,
    handle: ResizeHandle,
    cc: u8,
    cr: u8,
    page_cols: u8,
    page_rows: u8,
    allow_gutter: bool,
) -> GridRect {
    let max_c = page_cols.saturating_mul(2);
    let orig_r = orig.col.saturating_add(orig.col_span);
    let orig_b = orig.row.saturating_add(orig.row_span);
    let (mut c0, mut c1, r0, r1) = match handle {
        ResizeHandle::Nw => (
            cc.min(orig_r.saturating_sub(1)),
            orig_r,
            cr.min(orig_b.saturating_sub(1)),
            orig_b,
        ),
        ResizeHandle::Ne => (
            orig.col,
            cc.saturating_add(1).clamp(orig.col + 1, max_c),
            cr.min(orig_b.saturating_sub(1)),
            orig_b,
        ),
        ResizeHandle::Sw => (
            cc.min(orig_r.saturating_sub(1)),
            orig_r,
            orig.row,
            cr.saturating_add(1).clamp(orig.row + 1, page_rows),
        ),
        ResizeHandle::Se => (
            orig.col,
            cc.saturating_add(1).clamp(orig.col + 1, max_c),
            orig.row,
            cr.saturating_add(1).clamp(orig.row + 1, page_rows),
        ),
        ResizeHandle::N => (orig.col, orig_r, cr.min(orig_b.saturating_sub(1)), orig_b),
        ResizeHandle::S => (
            orig.col,
            orig_r,
            orig.row,
            cr.saturating_add(1).clamp(orig.row + 1, page_rows),
        ),
        ResizeHandle::W => (cc.min(orig_r.saturating_sub(1)), orig_r, orig.row, orig_b),
        ResizeHandle::E => (
            orig.col,
            cc.saturating_add(1).clamp(orig.col + 1, max_c),
            orig.row,
            orig_b,
        ),
    };

    if !allow_gutter && c0 < page_cols && c1 > page_cols {
        if orig.col < page_cols {
            c1 = page_cols.max(c0.saturating_add(1));
        } else {
            c0 = page_cols.min(c1.saturating_sub(1));
        }
    }

    GridRect::new(
        c0,
        r0,
        c1.saturating_sub(c0).max(1),
        r1.saturating_sub(r0).max(1),
    )
}

/// Computes the snapped target `GridRect` during an interactive move using continuous millimeter
/// displacement (`cur_mm - grab_mm`). This ensures:
/// 1. Grabbing the `✥` handle above a frame (even inside the top margin) can always reach row `0`.
/// 2. Moving horizontally across the center spine never freezes vertical motion or stutters.
#[allow(clippy::too_many_arguments)]
fn compute_grid_move_candidate(
    orig: GridRect,
    orig_rect_mm: lumaprint_geom::RectMm,
    grab_mm: (f64, f64),
    cur_mm: (f64, f64),
    geom: &ZineGeometry,
    margins: lumazine_doc::PageMarginsMm,
    page_cols: u8,
    page_rows: u8,
    allow_gutter: bool,
) -> GridRect {
    let trim_w = geom.trim_size.width_mm.max(1.0);
    let trim_h = geom.trim_size.height_mm.max(1.0);
    let cols_f = f64::from(page_cols.max(1));
    let rows_f = f64::from(page_rows.max(1));
    let max_c = page_cols.saturating_mul(2);

    let left_area_x0 = margins.outer_mm;
    let right_area_x0 = trim_w + margins.inner_gutter_mm;
    let area_w = (trim_w - margins.outer_mm - margins.inner_gutter_mm).max(1.0);
    let cell_w_mm = (area_w / cols_f).max(0.1);

    let area_y0 = margins.top_mm;
    let area_h = (trim_h - margins.top_mm - margins.bottom_mm).max(1.0);
    let cell_h_mm = (area_h / rows_f).max(0.1);

    let dx_mm = cur_mm.0 - grab_mm.0;
    let dy_mm = cur_mm.1 - grab_mm.1;

    // Vertical: uniform continuous grid across 0..page_rows (zero margin deadzone, always reaches row 0)
    let orig_y_grid = area_y0 + (f64::from(orig.row) / rows_f) * area_h;
    let target_y_grid = orig_y_grid + dy_mm;
    let max_r = f64::from(page_rows.saturating_sub(orig.row_span));
    let new_r = ((target_y_grid - area_y0) / cell_h_mm)
        .round()
        .clamp(0.0, max_r) as u8;

    // Horizontal: continuous mm displacement projected onto left/right page grid without spine deadzone
    let orig_x_grid = if orig.col < page_cols {
        left_area_x0 + (f64::from(orig.col) / cols_f) * area_w
    } else {
        right_area_x0 + (f64::from(orig.col.saturating_sub(page_cols)) / cols_f) * area_w
    };
    let target_x_grid = orig_x_grid + dx_mm;
    let target_center_x = orig_rect_mm.x_mm + orig_rect_mm.width_mm * 0.5 + dx_mm;

    let new_c = if !allow_gutter && orig.col_span <= page_cols {
        let max_page_c = f64::from(page_cols.saturating_sub(orig.col_span));
        if target_center_x < trim_w {
            ((target_x_grid - left_area_x0) / cell_w_mm)
                .round()
                .clamp(0.0, max_page_c) as u8
        } else {
            let rc = ((target_x_grid - right_area_x0) / cell_w_mm)
                .round()
                .clamp(0.0, max_page_c) as u8;
            page_cols.saturating_add(rc)
        }
    } else {
        let raw_c = if target_x_grid < trim_w {
            ((target_x_grid - left_area_x0) / cell_w_mm)
                .round()
                .clamp(0.0, f64::from(page_cols)) as u8
        } else {
            let rc = ((target_x_grid - right_area_x0) / cell_w_mm)
                .round()
                .clamp(0.0, f64::from(page_cols)) as u8;
            page_cols.saturating_add(rc)
        };
        raw_c.min(max_c.saturating_sub(orig.col_span))
    };

    GridRect::new(new_c, new_r, orig.col_span, orig.row_span)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_handle_hit_test_matches_generous_14px_radius_and_7px_edges() {
        let r = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(300.0, 260.0));
        // 12 px off-center from NW corner is still caught inside the 14 px catch radius
        assert_eq!(
            hit_test_resize_handles(r, Pos2::new(88.0, 100.0)),
            Some(ResizeHandle::Nw)
        );
        // Mid-edge handles (N, S, W, E) caught within 14 px
        assert_eq!(
            hit_test_resize_handles(r, Pos2::new(205.0, 111.0)),
            Some(ResizeHandle::N)
        );
        assert_eq!(
            hit_test_resize_handles(r, Pos2::new(309.0, 180.0)),
            Some(ResizeHandle::E)
        );
        // Anywhere along the frame border within ±7 px triggers edge resize
        assert_eq!(
            hit_test_resize_handles(r, Pos2::new(150.0, 265.0)),
            Some(ResizeHandle::S)
        );
        assert_eq!(
            hit_test_resize_handles(r, Pos2::new(95.0, 145.0)),
            Some(ResizeHandle::W)
        );
        // Interior center is not a resize handle
        assert_eq!(hit_test_resize_handles(r, Pos2::new(200.0, 180.0)), None);
    }

    #[test]
    fn move_handle_above_frame_can_always_move_into_top_grid_row_and_across_spine() {
        let geom = build_starter_project().geometry;
        let margins = lumazine_doc::PageMarginsMm::default();
        let orig = GridRect::new(2, 1, 6, 6);
        let orig_mm = project_grid_rect_mm(orig, BleedEdges::NONE, &geom, margins, 12, 12);

        // Simulate grabbing the `✥` move handle 8 mm ABOVE the frame (already inside the top margin!)
        let grab_mm = (orig_mm.x_mm + orig_mm.width_mm * 0.5, orig_mm.y_mm - 8.0);
        // Drag upward by 1 cell height (~10 mm): MUST reach row 0!
        let cell_h = (geom.trim_size.height_mm - margins.top_mm - margins.bottom_mm) / 12.0;
        let moved_up = compute_grid_move_candidate(
            orig,
            orig_mm,
            grab_mm,
            (grab_mm.0, grab_mm.1 - cell_h),
            &geom,
            margins,
            12,
            12,
            false,
        );
        assert_eq!(
            moved_up.row, 0,
            "dragging upward from row 1 must reach row 0"
        );

        // Drag diagonally across the spine when allow_gutter == false:
        // must snap cleanly to right page without freezing vertical movement!
        let moved_across = compute_grid_move_candidate(
            orig,
            orig_mm,
            grab_mm,
            (grab_mm.0 + 120.0, grab_mm.1 + 2.0 * cell_h),
            &geom,
            margins,
            12,
            12,
            false,
        );
        assert!(
            moved_across.col >= 12 && !moved_across.crosses_gutter(12),
            "crossing spine should snap cleanly onto right page: {moved_across:?}"
        );
        assert_eq!(
            moved_across.row, 3,
            "vertical motion must not freeze when crossing spine"
        );
    }

    #[test]
    fn resize_across_forbidden_spine_clamps_horizontal_only() {
        let orig = GridRect::new(4, 2, 6, 4);
        // Drag SE corner into right page (col=15) and down to row=9 with allow_gutter=false
        let resized = compute_grid_resize_candidate(orig, ResizeHandle::Se, 15, 9, 12, 12, false);
        assert_eq!(resized.col, 4);
        assert_eq!(
            resized.col + resized.col_span,
            12,
            "clamped cleanly at spine"
        );
        assert_eq!(
            resized.row + resized.row_span,
            10,
            "vertical resize must not stall"
        );
    }

    #[test]
    fn user_settings_roundtrip_and_assign_photo_honors_default_fit() {
        let s = UserSettings {
            default_image_fit: ImageFit::Fill,
            grid_view_style: GridViewStyle::DashedLines,
            theme_label: Some("Pro Dark".to_string()),
            ui_scale: 1.1,
            lang: Some("de".to_string()),
        };
        let json = serde_json::to_string(&s).expect("serialize settings");
        let back: UserSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert_eq!(back, s);

        // Verify AssignPhoto applies project.default_image_fit for both Fit and Fill
        let mut proj = build_starter_project();
        let slot_id = proj.spreads[0].image_slots[0].id;
        let asset_id = AssetId(42);
        proj.default_image_fit = ImageFit::Fit;
        let mut session = ZineSession::new(proj);
        session
            .execute(ZineCommand::AssignPhoto {
                spread_index: 0,
                slot_id,
                asset_id: Some(asset_id),
            })
            .expect("assign fit");
        assert_eq!(
            session.project.spreads[0]
                .find_image_slot(slot_id)
                .map(|sl| sl.fit),
            Some(ImageFit::Fit)
        );

        session.project.default_image_fit = ImageFit::Fill;
        session
            .execute(ZineCommand::AssignPhoto {
                spread_index: 0,
                slot_id,
                asset_id: Some(asset_id),
            })
            .expect("assign fill");
        assert_eq!(
            session.project.spreads[0]
                .find_image_slot(slot_id)
                .map(|sl| sl.fit),
            Some(ImageFit::Fill)
        );
    }

    #[test]
    fn headless_ui_renders_pool_page_list_thumbs_text_edit_and_canvas_zoom() {
        let mut app = LumaZineApp::new();
        let ctx = Context::default();

        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1520.0, 960.0))),
            time: Some(0.016),
            ..Default::default()
        };

        // Frame 1: Spread Editor with miniature spread thumbnails populated
        let _ = ctx.run(raw.clone(), |ctx| app.render_ui(ctx));
        assert!(app.preview_texture.is_some());
        assert_eq!(
            app.spread_thumb_textures.len(),
            app.session.project.spreads.len()
        );
        assert!((ctx.zoom_factor() - 1.0).abs() < 1e-4);

        // Frame 2: Inline text editing active on CoverTitle
        app.editing_text_slot = app.session.project.spreads[0]
            .text_slots
            .first()
            .map(|t| t.id);
        let _ = ctx.run(raw.clone(), |ctx| app.render_ui(ctx));

        // Frame 3: Ctrl+Wheel zoom modifies canvas `app.zoom` without scaling egui `ctx.zoom_factor()`
        let mut wheel_raw = raw;
        wheel_raw.modifiers = egui::Modifiers::CTRL;
        wheel_raw.events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, 1.0),
            modifiers: egui::Modifiers::CTRL,
        });
        let before = app.zoom;
        let _ = ctx.run(wheel_raw, |ctx| app.render_ui(ctx));
        assert!(app.zoom > before, "Ctrl+Wheel should zoom canvas");
        assert!(
            (ctx.zoom_factor() - 1.0).abs() < 1e-4,
            "GUI zoom must stay 1.0"
        );
    }
}
