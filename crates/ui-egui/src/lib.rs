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
use i18n::tr;
use lumaprint_cms::{IccProfile, RenderingIntent};
use lumaprint_color::ImageBuffer16;
use lumaprint_doc::PrinterSettings;
use lumaprint_geom::{
    AxisAlign, DisplayUnit, RectMm, SizeMm, frame_pan_after_drag, frame_zoom_after_wheel,
    place_image_in_frame,
};
use lumaprint_i18n::{Language, set_language};
use lumaprint_text::TextCursor;
use lumaprint_ui_kit::{
    CanvasView, DockGeometry, DockInfo, DockLayout, DockOutput, DockPanel, DockSide,
    FilmstripPosition, IMAGE_ACTION_STRIP_HEIGHT, ImageAction, ImageActionState, ImageSection,
    MenuItem, Notices, PAGE_CARD_SPACING, PageCard, PageListPosition, PoolAction, PoolConfig,
    PoolEntry, ResizeHandle, SELECTION_COLOR, SELECTION_HANDLE_FILL, ScreenScale, TextBoxOnScreen,
    TextFormat, add_length_drag, add_length_slider, bar_group, bottom_dock,
    build_thumbnail_color_image, card_frame, dock_section, draw_dashed_line, draw_dashed_rect,
    draw_frame_guide, draw_resize_handles, draw_selection_frame, draw_sheet_rulers, fmt_mm,
    frame_align_controls, frame_align_menu, hit_test_resize_handles, image_action_strip,
    image_action_strip_frame, image_pool, image_section_controls, left_dock, menu_check,
    menu_entry, menu_heading, menu_radio, menu_style, menu_sub, notices_overlay, page_card_size,
    page_card_thumb_rect, paint_add_card, paint_page_card, paint_text_cursor, right_dock_header,
    rulers_toggle, screen_calibration_window, slot_guides_toggle, softproof_menu_entries,
    softproof_toolbar, sync_wayland_display_space, text_box_keyboard, text_box_pointer,
    text_format_bar, text_format_grid_rows, undo_redo_button, zoom_combo, zoom_menu_entries,
};
pub use lumaprint_ui_kit::{
    KdeTypography, ThemeKind, Tokens, apply_theme_and_typography, install_kde_system_fonts,
};
use lumaprint_ui_kit::{
    PrinterSettingsAction, PrinterSettingsView, printer_settings_section, truncate_label,
};
use lumazine_doc::{
    AssetId, BleedEdges, DuplexFlip, DuplexOffset, GridRect, GutterRule, ImageFit, ImageSlot,
    MarkMode, PaperProfile, SlotId, TextAlign, TextFormatStyle, TextSlotFormat, TextStyleId,
    ZineGeometry, ZineProject,
};
use lumazine_engine::{ZineCommand, ZineSession};
use lumazine_grid::{
    BuiltinTemplate, PageSide, is_gutter_crossing_allowed, layout_frames, project_grid_rect_mm,
    snap_point_mm_to_grid_cell, solve_spread_layout,
};
use lumazine_impose::{
    PrintPassKind, SheetSide, build_print_passes, impose_saddle_stitch, solve_sheet_side,
};
use lumazine_render::render_sheet_side_16bit;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// LumaZine edits lengths in millimetres only (no unit setting yet).
const MM: DisplayUnit = DisplayUnit::Mm;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasMode {
    #[default]
    SpreadEditor,
    ImposedSheetPreview,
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
    /// A dock tab is dragged to move the dock (pool or sheet list).
    DockPanel(DockPanel),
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

/// Guides drawn on the page (paper and photos), independent of the UI theme: the layout grid
/// stays a faint light grey, frame guides stay clearly visible above it.
const GRID_GUIDE_COLOR: Color32 = Color32::from_rgba_premultiplied(94, 94, 94, 150);
const FRAME_GUIDE_COLOR: Color32 = Color32::from_rgb(78, 88, 104);

/// Distinct visual color for text slot frames (clearly separated from blue image slot frames).
const TEXT_FRAME_COLOR: Color32 = Color32::from_rgb(195, 130, 255);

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
    /// Theme as [`ThemeKind::settings_key`] (language-independent, same as LumaPrint).
    #[serde(default)]
    ui_theme: Option<String>,
    #[serde(default = "default_ui_scale")]
    ui_scale: f32,
    #[serde(default)]
    lang: Option<String>,
    /// Dock placement and open state (same meaning as in LumaPrint).
    #[serde(default)]
    pool_position: FilmstripPosition,
    #[serde(default)]
    page_list_position: PageListPosition,
    #[serde(default)]
    left_dock_collapsed: bool,
    #[serde(default)]
    bottom_dock_collapsed: bool,
    #[serde(default)]
    right_dock_collapsed: bool,
    /// Screen calibration for the real-size zoom: physical screen pixels per millimeter.
    #[serde(default)]
    screen_pixels_per_mm: Option<f32>,
    /// Recently chosen fonts, shown first in the font list.
    #[serde(default)]
    recent_fonts: Vec<String>,
    /// Recently opened or saved projects, newest first (*File → Recent projects*).
    #[serde(default)]
    recent_projects: Vec<PathBuf>,
    /// Measured duplex offsets per printer and paper size (*Settings → Duplex calibration*).
    #[serde(default)]
    duplex_offsets: Vec<DuplexOffset>,
}

fn default_ui_scale() -> f32 {
    1.0
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            default_image_fit: ImageFit::Fit,
            grid_view_style: GridViewStyle::Blocks,
            ui_theme: None,
            ui_scale: 1.0,
            lang: None,
            pool_position: FilmstripPosition::default(),
            page_list_position: PageListPosition::default(),
            left_dock_collapsed: false,
            bottom_dock_collapsed: false,
            right_dock_collapsed: false,
            screen_pixels_per_mm: None,
            recent_fonts: Vec::new(),
            recent_projects: Vec::new(),
            duplex_offsets: Vec::new(),
        }
    }
}

impl UserSettings {
    fn dock_layout(&self) -> DockLayout {
        let mut dock = DockLayout {
            left_collapsed: self.left_dock_collapsed,
            bottom_collapsed: self.bottom_dock_collapsed,
            right_collapsed: self.right_dock_collapsed,
            ..DockLayout::default()
        };
        dock.set_page_list_position(self.page_list_position);
        dock.set_pool_position(self.pool_position);
        dock.left_collapsed = self.left_dock_collapsed;
        dock.bottom_collapsed = self.bottom_dock_collapsed;
        dock.right_collapsed = self.right_dock_collapsed;
        dock
    }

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
    pub lang: Language,
    pub lang_override: Option<Language>,
    pub theme_kind: ThemeKind,
    pub tokens: Tokens,
    pub kde_typography: KdeTypography,
    pub ui_scale: f32,
    pub default_image_fit: ImageFit,
    pub grid_view_style: GridViewStyle,
    pub canvas_mode: CanvasMode,
    pub settings_tab: SettingsTab,
    /// Zoom and pan of the canvas: Fit (default) or real size (`100 %` = paper size).
    pub view: CanvasView,
    /// Screen scale for the real-size zoom (monitor size from EDID, manual calibration).
    screen: ScreenScale,
    show_screen_calibration: bool,
    /// *Settings → Duplex calibration* dialog open.
    show_duplex_calibration: bool,
    /// The calibration dialog calibrates the cover paper (else the inner paper).
    calibration_cover: bool,
    /// Result or error of the last calibration print.
    calibration_status: Option<(String, bool)>,
    /// Measured duplex offsets per printer and paper size (app settings); copied into every
    /// session, which uses them when printing.
    duplex_offsets: Vec<DuplexOffset>,
    /// Resolution of the current preview texture (grows with the zoom).
    preview_dpi: u32,

    // Dock layout & collapsibility (matching LumaPrint)
    pub dock: DockLayout,
    /// Central canvas area of the last frame (for the dock drop zones).
    last_canvas_area: Rect,
    /// The work area above the bottom dock: notices sit at its bottom centre.
    notice_area: Rect,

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
    /// Messages over the bottom centre of the work area (saved, imported, errors).
    pub notices: Notices,
    /// Result of the last print pass (shown below the print buttons): text, failed.
    print_status: Option<(String, bool)>,

    // Internal Drag & Drop + Interactive Grid Resize/Move/Create state
    active_drag: Option<DragPayload>,
    grid_drag: Option<GridDragOp>,
    last_drag_pos: Option<Pos2>,
    last_pool_rect: Rect,
    /// Pool area of the previous frame (`last_pool_rect` is rebuilt while drawing).
    prev_pool_rect: Rect,
    last_canvas_slot_rects: Vec<(SlotId, Rect)>,
    last_page_card_rects: Vec<(usize, Rect)>,
    /// Image frames on the sheet list thumbnails (spread, frame, screen rect, photo), for drag and
    /// drop between them.
    last_card_slot_rects: Vec<(usize, SlotId, Rect, Option<AssetId>)>,

    // Cached preview textures
    preview_texture: Option<TextureHandle>,
    preview_dirty: bool,
    thumb_textures: HashMap<AssetId, TextureHandle>,
    spread_thumb_textures: HashMap<usize, TextureHandle>,
    spread_thumbs_dirty: bool,
    /// Text boxes rasterized by `lumaprint-text` in screen resolution (the printed line
    /// breaks), keyed by slot with a hash of text, style and pixel size.
    text_textures: HashMap<SlotId, TextBoxTexture>,
    /// Caret and selection of the text box being edited (`text_cursor_slot`).
    text_cursor: TextCursor,
    text_cursor_slot: Option<SlotId>,
    /// Frame under the last right click (`true` for a text frame), for its context menu.
    context_slot: Option<(SlotId, bool)>,
    /// Format style chosen in the layout dock, and its name being edited.
    selected_text_style: Option<TextStyleId>,
    /// Recently chosen fonts (saved in the user settings).
    recent_fonts: Vec<String>,
    recent_fonts_saved: Vec<String>,
    /// Development aid `--screenshot`: scene, target file, start time, shot requested.
    dev_shot: Option<DevShot>,
    text_style_name: String,
    last_applied_theme: Option<(ThemeKind, u32)>,
    /// The project as last opened, created or saved: it has unsaved changes when the current
    /// one differs.
    saved_project: lumazine_doc::ZineProject,
    /// Action waiting for the answer to *Save changes?*.
    pending_discard: Option<DiscardAction>,
    /// The window may close without asking (the user answered or there was nothing to save).
    close_confirmed: bool,
    recent_projects: Vec<PathBuf>,
    /// Slow work (loading, exporting, printing) that runs once the wait cursor shows.
    busy: Option<BusyJob>,
    /// Window title as last sent.
    window_title: String,
    /// Titles of the menu bar (File, View, Edit, Settings, Help) as last drawn.
    menu_title_rects: [Rect; 5],
}

/// What replaces or closes the current project (asked first when it has unsaved changes).
#[derive(Debug, Clone, PartialEq)]
enum DiscardAction {
    New,
    Open,
    OpenPath(PathBuf),
    Quit,
}

/// Slow work run in a later frame, so the wait cursor shows while it blocks the UI.
struct BusyJob {
    /// Frames with the wait cursor shown before the work runs.
    waited: u8,
    run: Box<dyn FnOnce(&mut LumaZineApp)>,
}

/// Length of *File → Recent projects*.
const RECENT_PROJECTS_MAX: usize = 10;

/// Puts `path` first in `recent`, without duplicates, at most [`RECENT_PROJECTS_MAX`].
fn remember_project(recent: &mut Vec<PathBuf>, path: &Path) {
    recent.retain(|p| p != path);
    recent.insert(0, path.to_path_buf());
    recent.truncate(RECENT_PROJECTS_MAX);
}

impl Default for LumaZineApp {
    fn default() -> Self {
        Self::new()
    }
}

/// Embedded 128×128 RGBA application icon (`share/icons/hicolor/128x128/apps/de.colorcube.lumazine.png`).
pub const APP_ICON_PNG: &[u8] =
    include_bytes!("../../../share/icons/hicolor/128x128/apps/de.colorcube.lumazine.png");

/// Decodes the embedded application icon into [`egui::IconData`] for the window (as LumaPrint does).
pub fn app_icon_data() -> egui::IconData {
    let decoder = png::Decoder::new(std::io::Cursor::new(APP_ICON_PNG));
    if let Ok(mut reader) = decoder.read_info() {
        let buf_len = reader.output_buffer_size().unwrap_or(128 * 128 * 4);
        let mut buf = vec![0_u8; buf_len];
        if let Ok(info) = reader.next_frame(&mut buf) {
            buf.truncate(info.buffer_size());
            return egui::IconData {
                rgba: buf,
                width: info.width,
                height: info.height,
            };
        }
    }
    egui::IconData::default()
}

impl LumaZineApp {
    /// Initializes process-wide language from the user environment before the first frame.
    pub fn init_language() -> Language {
        let lang = Language::from_env();
        set_language(lang);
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
        i18n::register();
        let saved = UserSettings::load();
        let lang_override = saved.lang.as_deref().and_then(Language::from_code);
        let lang = if let Some(l) = lang_override {
            set_language(l);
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
            .ui_theme
            .as_deref()
            .and_then(ThemeKind::from_settings_key)
            .unwrap_or_default();
        let ui_scale = saved.ui_scale.clamp(0.85, 1.35);
        let tokens = Tokens::for_kind(theme_kind);

        let saved_project = session.project.clone();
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
            view: CanvasView::default(),
            screen: ScreenScale::with_calibration(saved.screen_pixels_per_mm),
            show_screen_calibration: false,
            show_duplex_calibration: false,
            calibration_cover: false,
            calibration_status: None,
            duplex_offsets: saved.duplex_offsets.clone(),
            preview_dpi: PREVIEW_DPI_STEPS[0],
            dock: saved.dock_layout(),
            last_canvas_area: Rect::NOTHING,
            notice_area: Rect::NOTHING,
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
            notices: Notices::default(),
            print_status: None,
            active_drag: None,
            grid_drag: None,
            last_drag_pos: None,
            last_pool_rect: Rect::NOTHING,
            prev_pool_rect: Rect::NOTHING,
            last_canvas_slot_rects: Vec::new(),
            last_page_card_rects: Vec::new(),
            last_card_slot_rects: Vec::new(),
            preview_texture: None,
            preview_dirty: true,
            thumb_textures: HashMap::new(),
            spread_thumb_textures: HashMap::new(),
            spread_thumbs_dirty: true,
            text_textures: HashMap::new(),
            text_cursor: TextCursor::default(),
            text_cursor_slot: None,
            context_slot: None,
            selected_text_style: None,
            recent_fonts: saved.recent_fonts.clone(),
            recent_fonts_saved: saved.recent_fonts.clone(),
            dev_shot: None,
            text_style_name: String::new(),
            last_applied_theme: None,
            saved_project,
            pending_discard: None,
            close_confirmed: false,
            recent_projects: saved.recent_projects.clone(),
            busy: None,
            window_title: String::new(),
            menu_title_rects: [Rect::NOTHING; 5],
        }
    }

    fn save_user_settings(&self) {
        let settings = UserSettings {
            default_image_fit: self.default_image_fit,
            grid_view_style: self.grid_view_style,
            ui_theme: Some(self.theme_kind.settings_key()),
            ui_scale: self.ui_scale,
            lang: self.lang_override.map(|l| l.code().to_string()),
            pool_position: self.dock.pool,
            page_list_position: self.dock.page_list,
            left_dock_collapsed: self.dock.left_collapsed,
            bottom_dock_collapsed: self.dock.bottom_collapsed,
            right_dock_collapsed: self.dock.right_collapsed,
            screen_pixels_per_mm: self.screen.calibration,
            recent_fonts: self.recent_fonts.clone(),
            recent_projects: self.recent_projects.clone(),
            duplex_offsets: self.duplex_offsets.clone(),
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
                self.mark_saved();
                self.remember_recent_project(&path);
            }
            Err(e) => {
                self.notices.error(tr!(
                    "Could not open {file}: {error}",
                    file = path.display(),
                    error = e
                ));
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
            // The monitor's colour space is no change of the document.
            self.saved_project.print_setup.display_space = resolved;
            self.thumb_textures.clear();
            self.mark_all_previews_dirty();
        }
    }

    /// On-screen area the photo in `slot` is drawn in inside its frame `frame_px`
    /// (`None` for an empty slot or a photo that is not loaded).
    fn slot_image_screen_rect(&self, slot: &ImageSlot, frame_px: Rect) -> Option<Rect> {
        let (buf, _) = self.session.loaded_images.get(&slot.asset_id?)?;
        let (w, h) = if slot.rotation_quarter_turns % 2 == 1 {
            (buf.height, buf.width)
        } else {
            (buf.width, buf.height)
        };
        let frame = RectMm::new(
            f64::from(frame_px.min.x),
            f64::from(frame_px.min.y),
            f64::from(frame_px.width()),
            f64::from(frame_px.height()),
        );
        let d = place_image_in_frame(
            frame,
            f64::from(w) / f64::from(h.max(1)),
            slot.fit == ImageFit::Fill,
            f64::from(slot.zoom),
            (f64::from(slot.pan_x), f64::from(slot.pan_y)),
            slot.align,
        )
        .draw_rect;
        Some(Rect::from_min_size(
            Pos2::new(d.x_mm as f32, d.y_mm as f32),
            Vec2::new(d.width_mm as f32, d.height_mm as f32),
        ))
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
            slot.align,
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
            Err(e) => self.notices.error(e.to_string()),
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
        self.mark_saved();
    }

    /// The current project counts as saved (no question before it is replaced).
    fn mark_saved(&mut self) {
        self.saved_project = self.session.project.clone();
    }

    /// Whether the project has changes that are not saved.
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.session.project != self.saved_project
    }

    fn remember_recent_project(&mut self, path: &Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        remember_project(&mut self.recent_projects, &path);
        self.save_user_settings();
    }

    /// Runs `action`, after asking *Save changes?* when the project has unsaved changes.
    fn request(&mut self, action: DiscardAction) {
        if self.is_modified() {
            self.pending_discard = Some(action);
        } else {
            self.perform(action);
        }
    }

    fn perform(&mut self, action: DiscardAction) {
        match action {
            DiscardAction::New => self.action_new_project(),
            DiscardAction::Open => self.action_open_project_dialog(),
            DiscardAction::OpenPath(path) => {
                self.run_busy(move |app| app.open_project_file(path));
            }
            DiscardAction::Quit => self.close_confirmed = true,
        }
    }

    /// Runs `job` once the wait cursor is shown (it blocks the UI while it runs).
    fn run_busy(&mut self, job: impl FnOnce(&mut Self) + 'static) {
        self.busy = Some(BusyJob {
            waited: 0,
            run: Box::new(job),
        });
    }

    /// Runs the busy job after two frames with the wait cursor; keeps the cursor while waiting.
    fn step_busy(&mut self, ctx: &Context) {
        // Count frames, not passes: egui may run a frame twice.
        if ctx.output(|o| o.num_completed_passes) > 0 {
            return;
        }
        let Some(mut job) = self.busy.take() else {
            return;
        };
        if job.waited >= 2 {
            (job.run)(self);
        } else {
            job.waited += 1;
            self.busy = Some(job);
            ctx.request_repaint();
        }
    }

    /// *Save changes?* before an action that replaces or closes the project.
    fn draw_discard_dialog(&mut self, ctx: &Context) {
        let Some(action) = self.pending_discard.clone() else {
            return;
        };
        let mut answer = None;
        egui::Modal::new(egui::Id::new("lumazine_discard_changes")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading(tr!("Save changes?"));
            ui.add_space(6.0);
            let name = self
                .project_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(
                    || tr!("The new zine").to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
            ui.label(format!(
                "{name}: {}",
                tr!("the changes are lost if you do not save them.")
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(tr!("Save")).clicked() {
                    answer = Some(1);
                }
                if ui.button(tr!("Don't save")).clicked() {
                    answer = Some(2);
                }
                if ui.button(tr!("Cancel")).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    answer = Some(0);
                }
            });
        });
        match answer {
            Some(1) => {
                self.pending_discard = None;
                self.action_save_project(false);
                if !self.is_modified() {
                    self.perform(action);
                }
            }
            Some(2) => {
                self.pending_discard = None;
                self.perform(action);
            }
            Some(_) => self.pending_discard = None,
            None => {}
        }
    }

    /// Quit: the window close (title bar, *File → Quit*, Ctrl+Q) asks first when the project
    /// has unsaved changes; the window title shows the project and a `*` for changes.
    fn handle_close_and_title(&mut self, ctx: &Context) {
        if ctx.input(|i| i.viewport().close_requested())
            && !self.close_confirmed
            && self.is_modified()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending_discard = Some(DiscardAction::Quit);
        }
        if self.close_confirmed && self.pending_discard.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let name = self
            .project_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(
                || tr!("New zine").to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
        let title = format!(
            "{}{name} – LumaZine",
            if self.is_modified() { "* " } else { "" }
        );
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    fn action_open_project_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LumaZine", &["lumazine"])
            .pick_file()
        {
            self.run_busy(move |app| app.open_project_file(path));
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
                    self.mark_saved();
                    self.remember_recent_project(&path);
                    self.notices.info(tr!(
                        "Saved {file}",
                        file = path.file_name().unwrap_or_default().to_string_lossy()
                    ));
                }
                Err(e) => self
                    .notices
                    .error(tr!("Could not save: {error}", error = e)),
            }
        }
    }

    fn action_import_photos_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter("Images", &["tif", "tiff", "png", "jpg", "jpeg"])
            .pick_files()
        {
            self.run_busy(move |app| app.import_photos(files));
        }
    }

    /// Adds photos to the pool and reports how many came in and which failed.
    fn import_photos(&mut self, files: Vec<PathBuf>) {
        let mut imported = 0;
        for f in files {
            match self.session.import_photo(&f) {
                Ok(_) => imported += 1,
                Err(e) => self.notices.error(tr!(
                    "Could not import {file}: {error}",
                    file = f.file_name().unwrap_or_default().to_string_lossy(),
                    error = e
                )),
            }
        }
        if imported > 0 {
            self.notices
                .info(tr!("{count} image(s) imported.", count = imported));
        }
        self.mark_all_previews_dirty();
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

        // Ctrl + wheel zooms and the wheel pans the canvas: see `CanvasView::handle_input`.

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
        let mut trigger_quit = false;
        let mut zoom_delta: f32 = 0.0;
        let mut zoom_reset = false;
        let mut delete_pressed = false;

        ctx.input(|i| {
            if !i.modifiers.any() {
                if i.key_pressed(Key::Delete) {
                    delete_pressed = true;
                }
                if i.key_pressed(Key::F8) {
                    self.dock.toggle_bottom();
                }
                if i.key_pressed(Key::F9) {
                    self.dock.toggle_left();
                }
                if i.key_pressed(Key::F10) {
                    self.dock.toggle_right();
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
            } else if !shift && i.key_pressed(Key::Q) {
                trigger_quit = true;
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
            self.view.fit();
        } else if zoom_delta > 0.001 {
            self.view.zoom_in();
        } else if zoom_delta < -0.001 {
            self.view.zoom_out();
        }

        // Delete: first the photo, then the empty frame itself.
        if delete_pressed
            && !ctx.wants_keyboard_input()
            && let Some(slot_id) = self.selected_image_slot
        {
            if self.is_empty_image_slot(slot_id) {
                self.run_cmd(ZineCommand::RemoveSlot {
                    spread_index: self.active_spread,
                    slot_id,
                });
                self.selected_image_slot = None;
            } else {
                self.run_cmd(ZineCommand::AssignPhoto {
                    spread_index: self.active_spread,
                    slot_id,
                    asset_id: None,
                });
            }
        }
        // Typing into a selected empty frame makes it a text frame.
        if self.canvas_mode == CanvasMode::SpreadEditor
            && !ctx.wants_keyboard_input()
            && let Some(slot_id) = self.selected_image_slot
            && self.is_empty_image_slot(slot_id)
        {
            let typed: String = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect()
            });
            if !typed.trim().is_empty() {
                self.turn_into_text_frame(slot_id, typed);
                // The typed text is in the frame now: the editor that starts in this frame
                // must not insert it again.
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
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
            self.request(DiscardAction::Open);
        }
        if trigger_new {
            self.request(DiscardAction::New);
        }
        if trigger_quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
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

        self.step_busy(ctx);
        self.sync_display_color_space();
        // The text box that ended editing gives the keyboard focus back (app shortcuts).
        if let Some(old) = self.text_cursor_slot
            && self.editing_text_slot != Some(old)
        {
            ctx.memory_mut(|m| m.surrender_focus(text_box_id(old)));
            self.text_cursor_slot = None;
        }
        self.screen.refresh(ctx);
        self.view.points_per_mm = self.screen.points_per_mm(ctx.pixels_per_point());
        if self.show_screen_calibration {
            let t = self.tokens;
            if screen_calibration_window(
                ctx,
                &t,
                &mut self.show_screen_calibration,
                &mut self.screen,
            ) {
                self.save_user_settings();
            }
        }
        if self.show_duplex_calibration {
            self.duplex_calibration_window(ctx);
        }
        self.handle_keyboard_and_wheel_shortcuts(ctx);

        // OS drag-and-drop for images & `.lumazine` projects
        let dropped_paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        let (projects, photos): (Vec<PathBuf>, Vec<PathBuf>) =
            dropped_paths.into_iter().partition(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lumazine"))
            });
        if let Some(p) = projects.into_iter().next() {
            self.request(DiscardAction::OpenPath(p));
        }
        if !photos.is_empty() {
            self.run_busy(move |app| app.import_photos(photos));
        }

        self.ensure_preview_texture(ctx);
        self.ensure_pool_thumbnails(ctx);
        self.ensure_spread_thumbnails(ctx);

        self.last_canvas_slot_rects.clear();
        self.last_page_card_rects.clear();
        self.last_card_slot_rects.clear();

        self.draw_top_menu_and_toolbar(ctx);

        self.prev_pool_rect = std::mem::replace(&mut self.last_pool_rect, Rect::NOTHING);
        // Same order as LumaPrint: full-width bottom dock, right dock, left dock, canvas
        // (with the in-canvas bottom dock).
        self.draw_bottom_dock_panel(ctx, None);
        self.draw_right_settings_panel(ctx);
        self.draw_left_dock(ctx);
        self.draw_central_canvas(ctx);

        // Complete internal drag-and-drop & render floating ghost preview
        self.handle_active_drag_overlay_and_drop(ctx);

        if self.show_about_modal {
            self.draw_about_modal(ctx);
        }
        self.draw_discard_dialog(ctx);
        if self
            .dev_shot
            .as_ref()
            .is_some_and(|s| s.scene != DevShotScene::Notices)
        {
            self.notices.clear();
        }
        let area = self.notice_area;
        if area.is_positive() {
            let t = self.tokens;
            notices_overlay(ctx, &t, area, &mut self.notices);
        }
        self.handle_close_and_title(ctx);
        if self.busy.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Wait);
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

        // A dock tab is dragged: highlight the drop zone, move the dock on release.
        if let DragPayload::DockPanel(panel) = payload {
            let geometry = self.dock_geometry(ctx);
            if let Some(pos) = self.last_drag_pos {
                let t = self.tokens;
                self.dock.draw_drop_zones(ctx, &t, &geometry, panel, pos);
            }
            if released {
                if let Some(pos) = self.last_drag_pos {
                    self.dock.drop_at(&geometry, panel, pos);
                }
                self.active_drag = None;
                self.last_drag_pos = None;
            }
            return;
        }

        // Paint floating thumbnail ghost while dragging
        if let Some(pos) = self.last_drag_pos {
            let asset_id = match payload {
                DragPayload::PoolImage(id) => id,
                DragPayload::SlotImage { asset_id, .. } => asset_id,
                DragPayload::DockPanel(_) => return,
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

            if let Some(pos) = drop_pos {
                self.drop_drag(payload, pos);
            }
        }
    }

    /// Completes a drag of `payload` released at `pos`: onto a frame on the canvas or on a sheet
    /// list thumbnail (place / swap), onto a sheet card (place), or a placed photo onto the pool
    /// (remove from its frame).
    fn drop_drag(&mut self, payload: DragPayload, pos: Pos2) {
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
                DragPayload::DockPanel(_) => {}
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

        // 2. Dropped onto a frame of a sheet list thumbnail: place or swap.
        if let Some(&(target_spread, target_slot, _, _)) = self
            .last_card_slot_rects
            .iter()
            .find(|(_, _, r, _)| r.contains(pos))
        {
            match payload {
                DragPayload::PoolImage(asset_id) => {
                    self.run_cmd(ZineCommand::AssignPhoto {
                        spread_index: target_spread,
                        slot_id: target_slot,
                        asset_id: Some(asset_id),
                    });
                }
                DragPayload::SlotImage {
                    spread_index,
                    slot_id,
                    ..
                } if (spread_index, slot_id) != (target_spread, target_slot) => {
                    self.run_cmd(ZineCommand::SwapSlotPhotos {
                        a_spread: spread_index,
                        a_slot: slot_id,
                        b_spread: target_spread,
                        b_slot: target_slot,
                    });
                }
                _ => {}
            }
            return;
        }

        // 3. Dropped onto a spread card in the Seitenliste?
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

        // 4. Dropped a placed slot image back over the Bilderpool -> remove from slot
        if let DragPayload::SlotImage {
            spread_index,
            slot_id,
            ..
        } = payload
            && self.last_pool_rect.contains(pos)
        {
            self.run_cmd(ZineCommand::AssignPhoto {
                spread_index,
                slot_id,
                asset_id: None,
            });
        }
    }

    fn ensure_preview_texture(&mut self, ctx: &Context) {
        if !self.preview_dirty && self.preview_texture.is_some() {
            return;
        }
        // Preview resolution follows the zoom (see `preview_dpi_for`); in SpreadEditor text is
        // drawn as crisp vector egui text.
        let preview_dpi = self.preview_dpi;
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

    /// Texture of a text box rasterized by `lumaprint-text` at `px_per_mm` screen pixels per
    /// millimeter, with its size in pixels. Rebuilt only when text, format or size change; the
    /// effective style (with the *fit to frame* size) is kept for the editor.
    fn text_texture(
        &mut self,
        ctx: &Context,
        slot: &lumazine_doc::TextSlot,
        rect_mm: RectMm,
        px_per_mm: f32,
    ) -> Option<(egui::TextureId, Vec2)> {
        const MAX_PX: f32 = 4096.0;
        let w = (rect_mm.width_mm as f32 * px_per_mm)
            .ceil()
            .clamp(1.0, MAX_PX) as usize;
        let h = (rect_mm.height_mm as f32 * px_per_mm)
            .ceil()
            .clamp(1.0, MAX_PX) as usize;
        let size_mm = (rect_mm.width_mm as f32, rect_mm.height_mm as f32);
        let key = text_box_key(slot, size_mm);
        let size = Vec2::new(w as f32, h as f32);
        if let Some(cached) = self.text_textures.get(&slot.id)
            && cached.key == key
            && cached.px_per_mm.to_bits() == px_per_mm.to_bits()
        {
            return Some((cached.texture.id(), size));
        }
        let style = lumazine_render::text_style(slot, size_mm);
        let mut alpha = vec![0.0_f32; w * h];
        lumaprint_text::rasterize(&slot.text, &style, size_mm, px_per_mm, |x, y, a| {
            if let Some(v) = alpha.get_mut(y as usize * w + x as usize) {
                *v = v.max(a);
            }
        });
        let (r, g, b) = (slot.color.r, slot.color.g, slot.color.b);
        let pixels = alpha
            .into_iter()
            .map(|a| Color32::from_rgba_unmultiplied(r, g, b, (a * 255.0).round() as u8))
            .collect();
        let image = egui::ColorImage {
            size: [w, h],
            pixels,
        };
        let texture = ctx.load_texture(
            format!("lumazine_text_{:?}", slot.id),
            image,
            TextureOptions::LINEAR,
        );
        let id = texture.id();
        self.text_textures.insert(
            slot.id,
            TextBoxTexture {
                key,
                px_per_mm,
                texture,
                style,
            },
        );
        Some((id, size))
    }

    /// Whether `slot_id` is an image frame without a photo on the active spread.
    fn is_empty_image_slot(&self, slot_id: SlotId) -> bool {
        self.session
            .project
            .spreads
            .get(self.active_spread)
            .and_then(|s| s.find_image_slot(slot_id))
            .is_some_and(|s| s.asset_id.is_none())
    }

    /// Makes the empty image frame `slot_id` a text frame holding `text` and starts editing it.
    fn turn_into_text_frame(&mut self, slot_id: SlotId, text: String) {
        self.run_cmd(ZineCommand::ConvertImageSlotToText {
            spread_index: self.active_spread,
            slot_id,
            text,
        });
        if self
            .session
            .project
            .spreads
            .get(self.active_spread)
            .and_then(|s| s.find_text_slot(slot_id))
            .is_some()
        {
            self.selected_image_slot = None;
            self.editing_text_slot = Some(slot_id);
            // Caret at the end of the text.
            self.text_cursor_slot = None;
        }
    }

    /// Context menu of an empty image frame.
    fn empty_frame_menu(&mut self, ui: &mut Ui, slot_id: SlotId) {
        menu_style(ui);
        if ui
            .add(MenuItem::new(tr!("Make text frame")).icon("T"))
            .clicked()
        {
            self.turn_into_text_frame(slot_id, String::new());
            ui.close_menu();
        }
        ui.separator();
        self.delete_frame_button(ui, slot_id);
    }

    /// Context menu of a text frame.
    fn text_frame_menu(&mut self, ui: &mut Ui, slot: &lumazine_doc::TextSlot) {
        menu_style(ui);
        if ui.add(MenuItem::new(tr!("✏ Edit text"))).clicked() {
            self.selected_image_slot = None;
            self.editing_text_slot = Some(slot.id);
            ui.close_menu();
        }
        let visibility = if slot.visible {
            tr!("👁 Hide text")
        } else {
            tr!("👁 Show text")
        };
        if ui.add(MenuItem::new(visibility)).clicked() {
            self.run_cmd(ZineCommand::UpdateTextSlot {
                spread_index: self.active_spread,
                slot_id: slot.id,
                text: slot.text.clone(),
                visible: !slot.visible,
            });
            ui.close_menu();
        }
        if slot.text.trim().is_empty() && ui.add(MenuItem::new(tr!("🖼 Make image frame"))).clicked()
        {
            if self.editing_text_slot == Some(slot.id) {
                self.editing_text_slot = None;
            }
            self.run_cmd(ZineCommand::ConvertTextSlotToImage {
                spread_index: self.active_spread,
                slot_id: slot.id,
            });
            ui.close_menu();
        }
        ui.separator();
        self.delete_frame_button(ui, slot.id);
    }

    fn delete_frame_button(&mut self, ui: &mut Ui, slot_id: SlotId) {
        if ui.add(MenuItem::new(tr!("🗑 Delete frame"))).clicked() {
            self.run_cmd(ZineCommand::RemoveSlot {
                spread_index: self.active_spread,
                slot_id,
            });
            if self.selected_image_slot == Some(slot_id) {
                self.selected_image_slot = None;
            }
            if self.editing_text_slot == Some(slot_id) {
                self.editing_text_slot = None;
            }
            ui.close_menu();
        }
    }

    /// Edits the text box `slot` on the canvas: caret and selection with mouse and keyboard,
    /// clipboard. `rect` is the box on screen at `scale` points per millimeter. The format bar
    /// sits in the action strip above the canvas.
    fn edit_text_box(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        slot: &lumazine_doc::TextSlot,
        rect: Rect,
        rect_mm: RectMm,
        scale: f32,
    ) {
        let size_mm = (rect_mm.width_mm as f32, rect_mm.height_mm as f32);
        if self.text_cursor_slot != Some(slot.id) {
            self.text_cursor = TextCursor::at(slot.text.len());
            self.text_cursor_slot = Some(slot.id);
        }
        let view = TextBoxOnScreen {
            id: text_box_id(slot.id),
            rect,
            points_per_mm: scale,
        };
        let layout_for = |text: &str| {
            let mut s = slot.clone();
            s.text = text.to_owned();
            let style = lumazine_render::text_style(&s, size_mm);
            lumaprint_text::geometry(text, &style, size_mm)
        };
        let style = self
            .text_textures
            .get(&slot.id)
            .filter(|c| c.key == text_box_key(slot, size_mm))
            .map(|c| c.style.clone());
        let geo = match style {
            Some(style) => lumaprint_text::geometry(&slot.text, &style, size_mm),
            None => layout_for(&slot.text),
        };

        let mut text = slot.text.clone();
        let mut cursor = self.text_cursor;
        text_box_pointer(ui, &view, &text, &mut cursor, &geo);
        let out = text_box_keyboard(ui, view.id, &mut text, &mut cursor, layout_for);
        self.text_cursor = cursor;
        if out.changed {
            self.run_cmd(ZineCommand::UpdateTextSlot {
                spread_index: self.active_spread,
                slot_id: slot.id,
                text: text.clone(),
                visible: slot.visible,
            });
        }
        if out.undo && self.session.undo() {
            self.mark_all_previews_dirty();
            self.clamp_indices();
        }
        if out.redo && self.session.redo() {
            self.mark_all_previews_dirty();
            self.clamp_indices();
        }
        if out.done {
            self.editing_text_slot = None;
            return;
        }
        let geo = if out.changed { layout_for(&text) } else { geo };
        let ink = Color32::from_rgb(slot.color.r, slot.color.g, slot.color.b);
        paint_text_cursor(ui, painter, &view, &self.text_cursor, &geo, ink);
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
                    let menu_0 = ui.menu_button(tr!("File"), |ui| {
                        menu_style(ui);
                        if menu_entry(ui, "🗋", tr!("New Zine"), "Ctrl+N") {
                            self.request(DiscardAction::New);
                        }
                        if menu_entry(ui, "🗁", tr!("Open Project…"), "Ctrl+O") {
                            self.request(DiscardAction::Open);
                        }
                        let recent: Vec<PathBuf> = self
                            .recent_projects
                            .iter()
                            .filter(|p| p.exists())
                            .cloned()
                            .collect();
                        ui.add_enabled_ui(!recent.is_empty(), |ui| {
                            menu_sub(ui, "", tr!("Recent projects"), |ui| {
                                for path in &recent {
                                    let name = path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    if ui
                                        .add(MenuItem::new(name))
                                        .on_hover_text(path.display().to_string())
                                        .clicked()
                                    {
                                        self.request(DiscardAction::OpenPath(path.clone()));
                                    }
                                }
                                ui.separator();
                                if menu_entry(ui, "", tr!("Clear list"), "") {
                                    self.recent_projects.clear();
                                    self.save_user_settings();
                                }
                            });
                        });
                        ui.separator();
                        if menu_entry(ui, "💾", tr!("Save Project"), "Ctrl+S") {
                            self.action_save_project(false);
                        }
                        if menu_entry(ui, "", tr!("Save As…"), "") {
                            self.action_save_project(true);
                        }
                        ui.separator();
                        if menu_entry(ui, "➕", tr!("Add images…"), "") {
                            self.action_import_photos_dialog();
                        }
                        ui.separator();
                        if menu_entry(ui, "🖼", tr!("Export all sheets as PNG…"), "")
                            && let Some(dir) = rfd::FileDialog::new().pick_folder()
                        {
                            self.run_busy(move |app| {
                                match app.session.render_all_sheets_to_dir(&dir, 360) {
                                    Ok(files) => app.notices.info(tr!(
                                        "{count} sheet(s) exported to {dir}.",
                                        count = files.len(),
                                        dir = dir.display()
                                    )),
                                    Err(e) => {
                                        app.notices.error(tr!("Export error: {error}", error = e))
                                    }
                                }
                            });
                        }
                        ui.separator();
                        if menu_entry(ui, "⏻", tr!("Quit"), "Ctrl+Q") {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    self.menu_title_rects[0] = menu_0.response.rect;

                    let menu_1 = ui.menu_button(tr!("View"), |ui| {
                        menu_style(ui);
                        if menu_radio(
                            ui,
                            self.canvas_mode == CanvasMode::SpreadEditor,
                            tr!("Spread Editor"),
                            "Ctrl+1",
                        ) {
                            self.canvas_mode = CanvasMode::SpreadEditor;
                            self.preview_dirty = true;
                        }
                        if menu_radio(
                            ui,
                            self.canvas_mode == CanvasMode::ImposedSheetPreview,
                            tr!("Imposed Print Sheet"),
                            "Ctrl+2",
                        ) {
                            self.canvas_mode = CanvasMode::ImposedSheetPreview;
                            self.preview_dirty = true;
                        }

                        ui.separator();
                        self.dock.view_menu_entries(ui, tr!("Print settings"));

                        ui.separator();
                        menu_check(ui, &mut self.show_slot_guides, tr!("Slot frames"), "Ctrl+G");
                        menu_check(
                            ui,
                            &mut self.show_grid_lines,
                            tr!("Layout grid (12×12)"),
                            "",
                        );
                        menu_check(ui, &mut self.show_rulers, tr!("Rulers"), "Ctrl+R");

                        ui.separator();
                        let mut sp = self.session.project.print_setup.softproof;
                        let sp_changed = softproof_menu_entries(ui, &mut sp);
                        if sp_changed {
                            self.session.project.print_setup.softproof = sp;
                            self.mark_all_previews_dirty();
                        }

                        ui.separator();
                        zoom_menu_entries(ui, &mut self.view);
                    });
                    self.menu_title_rects[1] = menu_1.response.rect;

                    let menu_2 = ui.menu_button(tr!("Edit"), |ui| {
                        menu_style(ui);
                        if ui
                            .add_enabled(
                                self.session.can_undo(),
                                MenuItem::new(tr!("Undo")).icon("⟲").shortcut("Ctrl+Z"),
                            )
                            .clicked()
                        {
                            self.session.undo();
                            self.mark_all_previews_dirty();
                            self.clamp_indices();
                        }
                        if ui
                            .add_enabled(
                                self.session.can_redo(),
                                MenuItem::new(tr!("Redo")).icon("⟳").shortcut("Ctrl+Y"),
                            )
                            .clicked()
                        {
                            self.session.redo();
                            self.mark_all_previews_dirty();
                            self.clamp_indices();
                        }
                        ui.separator();
                        if menu_entry(ui, "", tr!("Add +4 pages"), "") {
                            self.run_cmd(ZineCommand::AddPages4);
                        }
                        if ui
                            .add_enabled(
                                self.session.project.page_count >= 8,
                                MenuItem::new(tr!("Remove -4 pages")),
                            )
                            .clicked()
                        {
                            self.run_cmd(ZineCommand::RemovePages4);
                        }
                        ui.separator();
                        if menu_entry(ui, "🪄", tr!("Distribute pool onto sheets"), "") {
                            self.run_cmd(ZineCommand::AutoDistributePoolImages {
                                only_unassigned: true,
                            });
                        }
                        let any_placed = self
                            .session
                            .project
                            .spreads
                            .iter()
                            .flat_map(|s| &s.image_slots)
                            .any(|s| s.asset_id.is_some());
                        ui.add_enabled_ui(any_placed, |ui| {
                            menu_sub(ui, "", tr!("All images"), |ui| {
                                if menu_entry(ui, "📐", tr!("Fit into frame"), "") {
                                    self.run_cmd(ZineCommand::SetAllPhotosFit(ImageFit::Fit));
                                }
                                if menu_entry(ui, "⬛", tr!("Fill frame"), "") {
                                    self.run_cmd(ZineCommand::SetAllPhotosFit(ImageFit::Fill));
                                }
                                if ui
                                    .add(MenuItem::new(tr!("Remove from frames")).icon("🗑"))
                                    .on_hover_text(tr!(
                                        "The photos stay in the pool, the frames stay empty."
                                    ))
                                    .clicked()
                                {
                                    self.run_cmd(ZineCommand::RemoveAllPhotosFromFrames);
                                    self.selected_image_slot = None;
                                }
                            });
                        });
                    });
                    self.menu_title_rects[2] = menu_2.response.rect;

                    let menu_3 = ui.menu_button(tr!("Settings"), |ui| {
                        menu_style(ui);
                        menu_sub(ui, "", tr!("Default image fit"), |ui| {
                            for (fit, lbl) in [
                                (ImageFit::Fit, tr!("Fit image (entire image visible)")),
                                (ImageFit::Fill, tr!("Fill area (fill slot completely)")),
                            ] {
                                if menu_radio(ui, self.default_image_fit == fit, lbl, "") {
                                    self.default_image_fit = fit;
                                    self.session.project.default_image_fit = fit;
                                    self.save_user_settings();
                                }
                            }
                        });
                        menu_sub(ui, "", tr!("Grid view"), |ui| {
                            for (style, lbl) in [
                                (GridViewStyle::Blocks, tr!("Blocks")),
                                (GridViewStyle::DashedLines, tr!("Dashed lines (guides)")),
                            ] {
                                if menu_radio(ui, self.grid_view_style == style, lbl, "") {
                                    self.grid_view_style = style;
                                    self.save_user_settings();
                                }
                            }
                        });
                        ui.separator();
                        menu_sub(ui, "", tr!("Appearance"), |ui| {
                            menu_heading(ui, tr!("UI Theme"));
                            for tk in ThemeKind::ALL {
                                if menu_radio(ui, self.theme_kind == tk, tk.label(), "") {
                                    self.theme_kind = tk;
                                    self.save_user_settings();
                                }
                            }
                            ui.separator();
                            menu_heading(
                                ui,
                                &format!(
                                    "{} (KDE: {} {:.0} pt)",
                                    tr!("Font & scaling"),
                                    self.kde_typography.family_name,
                                    self.kde_typography.point_size
                                ),
                            );
                            for (scale, lbl) in [
                                (0.90_f32, tr!("90 % (compact)")),
                                (1.00_f32, tr!("100 % (KDE default)")),
                                (1.10_f32, tr!("110 % (larger)")),
                                (1.25_f32, tr!("125 % (large)")),
                            ] {
                                if menu_radio(ui, (self.ui_scale - scale).abs() < 0.02, lbl, "") {
                                    self.ui_scale = scale;
                                    self.save_user_settings();
                                }
                            }
                        });

                        menu_sub(ui, "", tr!("Language"), |ui| {
                            if menu_radio(
                                ui,
                                self.lang_override.is_none(),
                                tr!("System default"),
                                "",
                            ) {
                                self.lang_override = None;
                                self.lang = Self::init_language();
                                self.save_user_settings();
                            }
                            for l in Language::ALL {
                                if menu_radio(ui, self.lang_override == Some(l), l.label(), "") {
                                    self.lang_override = Some(l);
                                    self.lang = l;
                                    set_language(l);
                                    self.save_user_settings();
                                }
                            }
                        });
                        ui.separator();
                        if menu_entry(ui, "📏", tr!("Calibrate screen…"), "") {
                            self.show_screen_calibration = true;
                        }
                        if menu_entry(ui, "🎯", tr!("Duplex calibration…"), "") {
                            self.show_duplex_calibration = true;
                        }
                    });
                    self.menu_title_rects[3] = menu_3.response.rect;

                    let menu_4 = ui.menu_button(tr!("Help"), |ui| {
                        menu_style(ui);
                        if menu_entry(ui, "ℹ", tr!("About LumaZine…"), "") {
                            self.show_about_modal = true;
                        }
                    });
                    self.menu_title_rects[4] = menu_4.response.rect;
                });

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                // Row B: LumaPrint-style Global Toolbar
                ui.horizontal_wrapped(|ui| {
                    if undo_redo_button(ui, &t, true, self.session.can_undo())
                        .on_hover_text(tr!("Undo (Ctrl+Z)"))
                        .clicked()
                    {
                        self.session.undo();
                        self.mark_all_previews_dirty();
                        self.clamp_indices();
                    }
                    if undo_redo_button(ui, &t, false, self.session.can_redo())
                        .on_hover_text(tr!("Redo (Ctrl+Y)"))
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
                            tr!("▢ Spread"),
                        )
                        .on_hover_text(tr!("Edit active spread (Ctrl+1)"))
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
                                tr!("Sheets"),
                                self.session.project.page_count / 4
                            ),
                        )
                        .on_hover_text(tr!("Inspect imposed print sheets (Ctrl+2)"))
                        .clicked()
                    {
                        self.canvas_mode = CanvasMode::ImposedSheetPreview;
                        self.preview_dirty = true;
                    }

                    if slot_guides_toggle(ui, &t, self.show_slot_guides)
                        .on_hover_text(tr!("Show slot frames (Ctrl+G)"))
                        .clicked()
                    {
                        self.show_slot_guides = !self.show_slot_guides;
                    }
                    if draw_grid_toolbar_button(ui, &t, self.show_grid_lines)
                        .on_hover_text(tr!(
                            "Show 12×12 layout grid (drag on empty space to draw a new image frame)"
                        ))
                        .clicked()
                    {
                        self.show_grid_lines = !self.show_grid_lines;
                    }
                    if rulers_toggle(ui, &t, self.show_rulers)
                        .on_hover_text(tr!("Show rulers (Ctrl+R)"))
                        .clicked()
                    {
                        self.show_rulers = !self.show_rulers;
                    }

                    ui.separator();

                    // Zoom: Fit or real size (shared with LumaPrint)
                    zoom_combo(ui, &mut self.view);
                    ui.separator();

                    // Soft proof, paper white, viewing light & gamut warning (shared with LumaPrint)
                    let mut sp = self.session.project.print_setup.softproof;
                    let sp_changed = softproof_toolbar(ui, &mut sp);
                    if sp_changed {
                        self.session.project.print_setup.softproof = sp;
                        self.mark_all_previews_dirty();
                    }
                });
            });
    }

    fn dock_geometry(&self, ctx: &Context) -> DockGeometry {
        DockGeometry {
            screen: ctx.screen_rect(),
            canvas: self.last_canvas_area,
            pool: self.last_pool_rect,
        }
    }

    fn dock_info(&self) -> DockInfo {
        DockInfo {
            pool_count: self.session.project.photo_pool.assets.len(),
            page_count: self.session.project.spreads.len(),
            image_drag_active: matches!(
                self.active_drag,
                Some(DragPayload::PoolImage(_) | DragPayload::SlotImage { .. })
            ),
        }
    }

    /// Takes over the pool area and a started dock-tab drag from a drawn dock.
    fn apply_dock_output(&mut self, out: DockOutput) {
        if let Some(rect) = out.pool_rect {
            self.last_pool_rect = rect;
        }
        if let Some(panel) = out.drag
            && self.active_drag.is_none()
        {
            self.active_drag = Some(DragPayload::DockPanel(panel));
        }
    }

    /// Contents of a dock: the image pool or the sheet list.
    fn draw_dock_contents(&mut self, ui: &mut Ui, panel: DockPanel, side: DockSide) {
        match panel {
            DockPanel::Pool => self.draw_filmstrip_contents(ui, !side.is_vertical()),
            DockPanel::PageList => self.draw_page_list_contents(ui, !side.is_vertical()),
        }
    }

    fn draw_left_dock(&mut self, ctx: &Context) {
        let t = self.tokens;
        let info = self.dock_info();
        let mut dock = self.dock;
        let out = left_dock(ctx, &t, &mut dock, &info, |ui, panel, side| {
            self.draw_dock_contents(ui, panel, side);
        });
        self.dock = dock;
        self.apply_dock_output(out);
    }

    /// Bottom dock across the full width (`in_canvas: None`) or inside the canvas area.
    fn draw_bottom_dock_panel(&mut self, ctx: &Context, in_canvas: Option<&mut Ui>) {
        let t = self.tokens;
        let info = self.dock_info();
        let mut dock = self.dock;
        let out = bottom_dock(ctx, in_canvas, &t, &mut dock, &info, |ui, panel, side| {
            self.draw_dock_contents(ui, panel, side);
        });
        self.dock = dock;
        self.apply_dock_output(out);
    }

    fn draw_filmstrip_contents(&mut self, ui: &mut Ui, is_horizontal: bool) {
        let usage = self.session.project.photo_usage_counts();
        let entries: Vec<PoolEntry> = self
            .session
            .project
            .photo_pool
            .assets
            .values()
            .map(|asset| PoolEntry {
                id: asset.id.0,
                name: asset.display_name.clone(),
                detail: format!("{}×{}", asset.width_px, asset.height_px),
                pixel_size: (asset.width_px, asset.height_px),
                texture: self.thumb_textures.get(&asset.id).map(|t| t.id()),
                usage_count: usage.get(&asset.id).copied().unwrap_or(0),
                usage_pages: self.format_asset_pages(asset.id),
                selected: self.selected_pool_asset == Some(asset.id),
            })
            .collect();
        let cfg = PoolConfig {
            horizontal: is_horizontal,
            add_hover: tr!("Choose images to add to the image pool (or drag and drop them here)")
                .to_owned(),
            distribute_hover: tr!("Automatically distributes unplaced pool images onto free slots")
                .to_owned(),
            item_hover: tr!(
                "Drag onto a page or image slot (double-click to place, right-click for actions)"
            )
            .to_owned(),
            put_on_active: tr!("📥 Put on active spread / slot").to_owned(),
            put_on_new_page: None,
            crop: false,
            drop_back_highlight: matches!(self.active_drag, Some(DragPayload::SlotImage { .. }))
                && self
                    .last_drag_pos
                    .is_some_and(|p| self.prev_pool_rect.contains(p)),
        };
        let t = self.tokens;
        let out = image_pool(ui, &t, &entries, &mut self.pool_unused_only, &cfg);
        if self.last_pool_rect == Rect::NOTHING {
            self.last_pool_rect = out.list_rect;
        }

        for action in out.actions {
            match action {
                PoolAction::Add => self.action_import_photos_dialog(),
                PoolAction::AutoDistribute => self.run_cmd(ZineCommand::AutoDistributePoolImages {
                    only_unassigned: true,
                }),
                PoolAction::Select(id) => self.selected_pool_asset = Some(AssetId(id)),
                PoolAction::Place(id) | PoolAction::PutOnActiveSlot(id) => {
                    self.place_pool_asset_on_spread(self.active_spread, AssetId(id));
                }
                PoolAction::Dragging(id) => {
                    if self.active_drag.is_none() {
                        self.active_drag = Some(DragPayload::PoolImage(AssetId(id)));
                        self.selected_pool_asset = Some(AssetId(id));
                    }
                }
                // Not offered in LumaZine (see `PoolConfig`).
                PoolAction::PutOnNewPage(_) | PoolAction::Crop(_) => {}
                PoolAction::Rotate(id, quarter_turns) => {
                    self.transform_asset_instances(AssetId(id), quarter_turns, false, false);
                }
                PoolAction::FlipHorizontal(id) => {
                    self.transform_asset_instances(AssetId(id), 0, true, false);
                }
                PoolAction::FlipVertical(id) => {
                    self.transform_asset_instances(AssetId(id), 0, false, true);
                }
                PoolAction::Remove(id) => {
                    let asset_id = AssetId(id);
                    self.run_cmd(ZineCommand::RemovePhotoFromPool(asset_id));
                    self.thumb_textures.remove(&asset_id);
                    if self.selected_pool_asset == Some(asset_id) {
                        self.selected_pool_asset = None;
                    }
                }
            }
        }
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
                    labels.push(tr!("Cover").to_string());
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
        if is_horizontal {
            // Bottom dock: page count and buttons stacked at the left, cards to the right,
            // so the cards keep the full dock height.
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    self.draw_page_count_controls(ui);
                });
                ui.separator();
                self.draw_page_cards(ui, true);
            });
        } else {
            ui.horizontal_wrapped(|ui| self.draw_page_count_controls(ui));
            self.draw_page_cards(ui, false);
        }
    }

    /// Page count and the +4/-4 buttons (a zine grows by one folded sheet = 4 pages).
    fn draw_page_count_controls(&mut self, ui: &mut Ui) {
        let t = self.tokens;
        let pages = self.session.project.page_count;
        ui.label(
            RichText::new(format!(
                "{pages} {} ({} {})",
                tr!("pages"),
                pages / 4,
                tr!("sheets")
            ))
            .small()
            .color(t.text_dim),
        );
        if ui.small_button(tr!("+4 Pages")).clicked() {
            self.run_cmd(ZineCommand::AddPages4);
        }
        if ui
            .add_enabled(pages >= 8, egui::Button::new(tr!("-4 Pages")).small())
            .clicked()
        {
            self.run_cmd(ZineCommand::RemovePages4);
        }
    }

    fn draw_page_cards(&mut self, ui: &mut Ui, is_horizontal: bool) {
        let t = self.tokens;
        let spread_count = self.session.project.spreads.len();
        let center_idx = self.session.project.center_spread_index();
        // Spread thumbnails are about as wide as two pages side by side.
        let spread_aspect = self
            .spread_thumb_textures
            .values()
            .next()
            .map(|tex| tex.size_vec2())
            .filter(|sz| sz.y > 0.0)
            .map_or(1.4, |sz| sz.x / sz.y);
        let card_size = page_card_size(ui.available_size(), is_horizontal, spread_aspect);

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
                    let (card_rect, card_resp) =
                        ui.allocate_exact_size(card_size, Sense::click_and_drag());
                    this.last_page_card_rects.push((idx, card_rect));
                    // Image frames on the thumbnail: drag a photo onto another one to swap.
                    let thumb_size = this.spread_thumb_textures.get(&idx).map(|t| t.size_vec2());
                    let first_slot = this.last_card_slot_rects.len();
                    if let (Some(size), Some(solved)) =
                        (thumb_size, solve_spread_layout(&this.session.project, idx))
                    {
                        let thumb = page_card_thumb_rect(card_rect, size);
                        let sx = thumb.width() / solved.spread_width_mm.max(1.0) as f32;
                        let sy = thumb.height() / solved.spread_height_mm.max(1.0) as f32;
                        let spread = &this.session.project.spreads[idx];
                        for sr in &solved.image_rects {
                            let r = Rect::from_min_size(
                                thumb.min
                                    + Vec2::new(
                                        sr.rect_mm.x_mm as f32 * sx,
                                        sr.rect_mm.y_mm as f32 * sy,
                                    ),
                                Vec2::new(
                                    sr.rect_mm.width_mm as f32 * sx,
                                    sr.rect_mm.height_mm as f32 * sy,
                                ),
                            )
                            .intersect(thumb);
                            let asset = spread.find_image_slot(sr.slot_id).and_then(|s| s.asset_id);
                            this.last_card_slot_rects.push((idx, sr.slot_id, r, asset));
                        }
                    }
                    if card_resp.drag_started()
                        && let Some(pos) = ui.input(|i| i.pointer.press_origin())
                        && let Some(&(spread_index, slot_id, _, Some(asset_id))) = this
                            .last_card_slot_rects[first_slot..]
                            .iter()
                            .find(|(_, _, r, _)| r.contains(pos))
                    {
                        this.active_drag = Some(DragPayload::SlotImage {
                            spread_index,
                            slot_id,
                            asset_id,
                        });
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
                            tr!("Cover"),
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
                    let thumb = this
                        .spread_thumb_textures
                        .get(&idx)
                        .map(|tex| (tex.id(), tex.size_vec2()));
                    let p = ui.painter();
                    paint_page_card(
                        p,
                        &t,
                        card_rect,
                        &PageCard {
                            thumb,
                            caption: &caption,
                            active: is_active,
                            hovered: card_resp.hovered(),
                            // The ★ in the caption marks the center spread.
                            marked: None,
                            fold_line: true,
                        },
                    );

                    // A photo dragged over a frame of the thumbnail: that frame is the target.
                    let photo_drag = matches!(
                        this.active_drag,
                        Some(DragPayload::PoolImage(_) | DragPayload::SlotImage { .. })
                    );
                    let over_slot = this.last_drag_pos.filter(|_| photo_drag).and_then(|pos| {
                        this.last_card_slot_rects[first_slot..]
                            .iter()
                            .find(|(_, _, r, _)| r.contains(pos))
                            .map(|(_, _, r, _)| *r)
                    });
                    if let Some(r) = over_slot {
                        p.rect_stroke(
                            r,
                            CornerRadius::ZERO,
                            Stroke::new(2.0_f32, t.accent),
                            StrokeKind::Inside,
                        );
                    } else if matches!(this.active_drag, Some(DragPayload::PoolImage(_)))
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
                paint_add_card(ui.painter(), &t, add_rect, tr!("+ 4\nPages"));
                if add_resp
                    .on_hover_text(tr!("Add 4 new pages (1 sheet)"))
                    .clicked()
                {
                    this.run_cmd(ZineCommand::AddPages4);
                }
            };

            if is_horizontal {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = PAGE_CARD_SPACING;
                    paint_all(ui, self);
                });
            } else {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = PAGE_CARD_SPACING - 2.0;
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
        // Canvas surround of the theme (like LumaPrint).
        let canvas_backdrop = t.canvas;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(canvas_backdrop))
            .show(ctx, |ui| {
                // Bottom dock inside the canvas area (sheet list and/or pool below the sheet)
                self.draw_bottom_dock_panel(ctx, Some(ui));
                self.last_canvas_area = ui.max_rect();
                self.notice_area = ui.available_rect_before_wrap();
                if self.canvas_mode == CanvasMode::SpreadEditor {
                    // Image action strip, set off from the canvas like in LumaPrint
                    egui::TopBottomPanel::top("canvas_top_icon_action_strip")
                        .resizable(false)
                        .exact_height(IMAGE_ACTION_STRIP_HEIGHT)
                        .show_separator_line(true)
                        .frame(image_action_strip_frame(&t))
                        .show_inside(ui, |ui| {
                            // Everything in the strip sits vertically centered.
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_min_height(ui.available_height());
                                    self.draw_canvas_top_action_strip(ui);
                                },
                            );
                        });
                }
                egui::Frame::NONE.inner_margin(8.0).show(ui, |ui| {
                match self.canvas_mode {
                    // Image action strip: drawn above the margin, see above.
                    CanvasMode::SpreadEditor => {}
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
                                                RichText::new(tr!(
                                                    "{sheet_count} sheets ({side_count} printed sides):",
                                                    sheet_count = sheet_count,
                                                    side_count = side_count,
                                                ))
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
                                                    // Short side marker: F/B (front/back), German V/R.
                                                    let (side_short, side_name) = match side {
                                                        SheetSide::Front => (tr!("F"), tr!("Front")),
                                                        SheetSide::Back => (tr!("B"), tr!("Back")),
                                                    };
                                                    let lbl = format!(
                                                        "{} {}{} ({}|{})",
                                                        tr!("Sheet"),
                                                        sheet.sheet_index + 1,
                                                        side_short,
                                                        sp.left_page,
                                                        sp.right_page
                                                    );
                                                    let tip = tr!(
                                                        "Sheet {sheet}{cover} · {side}: p. {left} | p. {right}",
                                                        sheet = sheet.sheet_index + 1,
                                                        cover = if sheet.is_cover_sheet {
                                                            tr!(" (Cover)")
                                                        } else {
                                                            ""
                                                        },
                                                        side = side_name,
                                                        left = sp.left_page,
                                                        right = sp.right_page,
                                                    );
                                                    let btn = if active {
                                                        egui::Button::new(
                                                            RichText::new(lbl)
                                                                .strong()
                                                                .color(t.accent_text),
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
                // Room for the rulers and their labels left of / above the sheet.
                let ruler_px = if self.show_rulers { 30.0 } else { 0.0 };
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

                let (resp, painter) = ui.allocate_painter(avail, Sense::click_and_drag());
                // Fit (default) or real size; a sheet larger than the canvas pans (wheel,
                // middle drag), Ctrl + wheel zooms around the pointer.
                let area = Rect::from_min_max(resp.rect.min + Vec2::splat(ruler_px), resp.rect.max);
                let (canvas_rect, scale) =
                    self.view.layout(area, Vec2::new(phys_w, phys_h), 12.0);
                if self.view.handle_input(ui) {
                    ui.ctx().request_repaint();
                }
                // Sharper preview when zoomed in.
                let dpi = preview_dpi_for(scale * ui.ctx().pixels_per_point());
                if dpi != self.preview_dpi {
                    self.preview_dpi = dpi;
                    self.preview_dirty = true;
                }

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
                    draw_sheet_rulers(&painter, &t, canvas_rect, (phys_w, phys_h), scale, MM);
                }

                if self.canvas_mode == CanvasMode::SpreadEditor {
                    let is_center = self.session.project.is_center_spread(self.active_spread);
                    let spine_x = canvas_rect.center().x;
                    let spine_col = if is_center { t.success } else { t.warning };
                    draw_dashed_line(&painter, Pos2::new(spine_x, canvas_rect.top()), Pos2::new(spine_x, canvas_rect.bottom()), Stroke::new(1.5_f32, spine_col), 6.0, 4.0);
                    // Active page (target of the page layouts): a bar below its half.
                    let half = match self.active_page_side {
                        PageSide::Left => canvas_rect.left()..=spine_x,
                        PageSide::Right => spine_x..=canvas_rect.right(),
                    };
                    let bar_y = canvas_rect.bottom() + 9.0;
                    painter.hline(
                        (*half.start() + 2.0)..=(*half.end() - 2.0),
                        bar_y,
                        Stroke::new(3.0_f32, t.accent),
                    );

                    if self.show_grid_lines {
                        draw_spread_grid_overlay(
                            &painter,
                            canvas_rect,
                            scale,
                            &self.session.project,
                            self.active_spread,
                            self.grid_view_style,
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
                        let mut text_hit_rects: Vec<(SlotId, Rect)> = Vec::new();
                        let mut clicked_selected_handle = false;
                        let mut inline_text_editor_rect: Option<(SlotId, Rect, lumaprint_geom::RectMm)> =
                            None;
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

                            if self.grid_drag.is_none() && self.active_drag.is_none()
                                && let Some(hpos) = hover_pos {
                                    if mv_hit.contains(hpos) {
                                        ctx.set_cursor_icon(egui::CursorIcon::Grab);
                                    } else if let Some(handle) = hit_test_resize_handles(sel_r, hpos) {
                                        ctx.set_cursor_icon(handle.cursor());
                                    }
                                }

                            if resp.clicked()
                                && let Some(pos) = drag_origin
                                    && (mv_hit.contains(pos)
                                        || hit_test_resize_handles(sel_r, pos).is_some())
                                    {
                                        clicked_selected_handle = true;
                                    }

                            if resp.drag_started()
                                && self.grid_drag.is_none()
                                && self.active_drag.is_none()
                                && let Some(orig) = drag_origin {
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

                        // Dragging inside the edited text box selects text, it does not drag
                        // the photo below.
                        let editing_text_rect = selected_handle_target
                            .and_then(|(_, is_text, _, _, r)| is_text.then_some(r));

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
                                let col = if is_hovered {
                                    SELECTION_COLOR
                                } else {
                                    FRAME_GUIDE_COLOR
                                };
                                // The guide lies under the photo (covered edges are left out);
                                // on hover the whole frame is shown to identify it.
                                let image_r = slot_opt
                                    .as_ref()
                                    .filter(|_| !is_hovered)
                                    .and_then(|sl| self.slot_image_screen_rect(sl, r));
                                draw_frame_guide(
                                    &painter,
                                    r,
                                    image_r,
                                    Stroke::new(1.4_f32, col),
                                    6.0,
                                    4.0,
                                );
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

                            if resp.clicked() && !clicked_selected_handle
                                && let Some(pos) = resp.interact_pointer_pos()
                                    && r.contains(pos) {
                                        clicked_image_slot = Some(srect.slot_id);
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
                                && let Some(pos) = drag_origin
                                    && r.contains(pos)
                                    && !editing_text_rect.is_some_and(|tr| tr.contains(pos)) {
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

                        // Drag on an empty area creates a new frame (snapped to the grid, shown or
                        // not). Not inside a text frame: there the drag selects text.
                        if !hit_any_slot
                            && resp.drag_started()
                            && self.grid_drag.is_none()
                            && self.active_drag.is_none()
                            && let Some(pos) = drag_origin
                                && canvas_rect.contains(pos)
                                && !solved
                                    .text_rects
                                    .iter()
                                    .any(|tr| mm_to_canvas_rect(tr.rect_mm).contains(pos)) {
                                    let cell = pos_to_cell(pos);
                                    self.grid_drag = Some(GridDragOp::CreateImage {
                                        anchor_cell: cell,
                                        preview: GridRect::new(cell.0, cell.1, 1, 1),
                                    });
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
                            text_hit_rects.push((tslot.id, r));

                            // Text frames: same blue selection while editing as image frames;
                            // violet guide + 'T' badge on hover keep them distinct from image frames.
                            if is_editing {
                                draw_selection_frame(&painter, r);
                                draw_resize_handles(&painter, r, hover_pos);
                                draw_move_handle(&painter, move_handle_rect(r, canvas_rect), hover_pos);
                                inline_text_editor_rect = Some((tslot.id, r, trect.rect_mm));
                            } else {
                                if self.show_slot_guides || is_hovered {
                                    let frame_col = if is_hovered {
                                        TEXT_FRAME_COLOR
                                    } else {
                                        TEXT_FRAME_COLOR.gamma_multiply(0.7)
                                    };
                                    draw_dashed_rect(&painter, r, Stroke::new(1.2_f32, frame_col), 3.0, 3.0);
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

                            }
                            if tslot.text.is_empty() {
                                if !is_editing {
                                    let (anchor, pos) = match tslot.align {
                                        TextAlign::Left => (Align2::LEFT_TOP, r.left_top()),
                                        TextAlign::Center => (Align2::CENTER_TOP, r.center_top()),
                                        TextAlign::Right => (Align2::RIGHT_TOP, r.right_top()),
                                    };
                                    painter.text(
                                        pos,
                                        anchor,
                                        tr!("Click to edit text…"),
                                        FontId::proportional(12.0),
                                        TEXT_FRAME_COLOR.gamma_multiply(0.75),
                                    );
                                }
                            } else {
                                {
                                    // Same layout engine as the print: the screen shows the
                                    // printed line breaks.
                                    let ppp = ctx.pixels_per_point();
                                    if let Some((tex, size_px)) =
                                        self.text_texture(ctx, &tslot, trect.rect_mm, scale * ppp)
                                    {
                                        painter.image(
                                            tex,
                                            Rect::from_min_size(r.min, size_px / ppp),
                                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                            // Hidden text (not printed) stays faintly visible for editing.
                                            if tslot.visible {
                                                Color32::WHITE
                                            } else {
                                                Color32::WHITE.gamma_multiply(0.3)
                                            },
                                        );
                                    }
                                }
                            }

                            if resp.clicked() && !clicked_selected_handle
                                && let Some(pos) = resp.interact_pointer_pos()
                                    && r.contains(pos) {
                                        clicked_text_slot = Some(tslot.id);
                                    }
                        }

                        // A click on a half of the spread makes it the active page (page layouts).
                        if resp.clicked()
                            && let Some(pos) = resp.interact_pointer_pos()
                            && canvas_rect.contains(pos)
                        {
                            self.active_page_side = if pos.x < canvas_rect.center().x {
                                PageSide::Left
                            } else {
                                PageSide::Right
                            };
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

                        // Double click into an empty image frame: it becomes a text frame.
                        if resp.double_clicked()
                            && let Some(pos) = resp.interact_pointer_pos()
                            && !text_hit_rects.iter().any(|(_, r)| r.contains(pos))
                            && let Some(&(sid, _)) =
                                self.last_canvas_slot_rects.iter().find(|(_, r)| r.contains(pos))
                            && self.is_empty_image_slot(sid)
                        {
                            self.turn_into_text_frame(sid, String::new());
                        }

                        // Edit the selected text box directly on the page (caret, selection,
                        // format bar), laid out exactly like the print.
                        if let Some((tid, rect, rect_mm)) = inline_text_editor_rect
                            && let Some(tslot) = self
                                .session
                                .project
                                .spreads
                                .get(self.active_spread)
                                .and_then(|s| s.find_text_slot(tid))
                                .cloned()
                        {
                            self.edit_text_box(ui, &painter, &tslot, rect, rect_mm, scale);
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
                        if shift_scroll.abs() > 0.01
                            && let Some(hpos) = pointer_pos
                                && let Some(&(slot_id, _)) = self
                                    .last_canvas_slot_rects
                                    .iter()
                                    .find(|(_, r)| r.contains(hpos))
                                    && let Some(slot) = self
                                        .session
                                        .project
                                        .spreads
                                        .get(self.active_spread)
                                        .and_then(|s| s.find_image_slot(slot_id))
                                        .cloned()
                                        && slot.asset_id.is_some() {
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

                        // Shift+Drag (or Alt+Drag) pans image inside selected slot (matching LumaPrint)
                        if resp.dragged()
                            && self.grid_drag.is_none()
                            && self.active_drag.is_none()
                            && ctx.input(|i| i.modifiers.shift || i.modifiers.alt)
                            && let Some(slot_id) = self.selected_image_slot {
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

                        // Frame under the right click (text frames lie above image frames)
                        if resp.secondary_clicked()
                            && let Some(pos) = resp.interact_pointer_pos()
                        {
                            self.context_slot = text_hit_rects
                                .iter()
                                .find(|(_, r)| r.contains(pos))
                                .map(|(id, _)| (*id, true))
                                .or_else(|| {
                                    self.last_canvas_slot_rects
                                        .iter()
                                        .find(|(_, r)| r.contains(pos))
                                        .map(|(id, _)| (*id, false))
                                });
                            if let Some((sid, false)) = self.context_slot {
                                self.selected_image_slot = Some(sid);
                                self.editing_text_slot = None;
                            }
                        }
                        if let Some((tid, true)) = self.context_slot {
                            if let Some(tslot) = self
                                .session
                                .project
                                .spreads
                                .get(self.active_spread)
                                .and_then(|s| s.find_text_slot(tid))
                                .cloned()
                            {
                                resp.context_menu(|ui| self.text_frame_menu(ui, &tslot));
                            }
                        } else

                        // LumaPrint-matched image context menu on canvas slot (with icons, no radio buttons)
                        if let Some(slot_id) = self.selected_image_slot
                            && let Some(slot) = self
                                .session
                                .project
                                .spreads
                                .get(self.active_spread)
                                .and_then(|s| s.find_image_slot(slot_id))
                                .cloned()
                                {
                                    resp.context_menu(|ui| {
                                        menu_style(ui);
                                        if slot.asset_id.is_none() {
                                            self.empty_frame_menu(ui, slot_id);
                                            return;
                                        }
                                        let fit_lbl = if self.default_image_fit == ImageFit::Fit {
                                            tr!("📐 Fit image (default)")
                                        } else {
                                            tr!("📐 Fit image")
                                        };
                                        let fill_lbl = if self.default_image_fit == ImageFit::Fill {
                                            tr!("⬛ Fill area (default)")
                                        } else {
                                            tr!("⬛ Fill area")
                                        };
                                        if ui.add(MenuItem::new(fit_lbl)).clicked() {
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
                                        if ui.add(MenuItem::new(fill_lbl)).clicked() {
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
                                        if let Some(cmd) = self.draw_frame_align(ui, &slot, true) {
                                            self.run_cmd(cmd);
                                        }
                                        ui.separator();
                                        if ui
                                            .add(MenuItem::new(tr!("↺ Rotate 90° left")))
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
                                            .add(MenuItem::new(tr!("↻ Rotate 90° right")))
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
                                            .add(MenuItem::new(tr!("↔ Flip horizontally")))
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
                                            .add(MenuItem::new(tr!("↕ Flip vertically")))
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
                                            .add(MenuItem::new(tr!("✕ Remove image from slot")))
                                            .clicked()
                                        {
                                            self.run_cmd(ZineCommand::AssignPhoto {
                                                spread_index: self.active_spread,
                                                slot_id,
                                                asset_id: None,
                                            });
                                            ui.close_menu();
                                        }
                                        self.delete_frame_button(ui, slot_id);
                                    });
                                }
                    }
                }
                });
            });
    }

    /// Top canvas image action strip ported 1:1 from `LumaPrint` (`draw_canvas_top_icon_strip`):
    /// frameless 32×32 vector icons for Fit, Fill, Rotate -90°/+90°, Flip H/V, and Remove from slot.
    /// Popup of the crop icon: the image section of the selected frame (zoom and pan).
    /// LumaZine does not crop the source image; each frame shows its own section.
    fn draw_frame_crop_popup(&self, ui: &mut Ui, slot: &ImageSlot) -> Option<ZineCommand> {
        let t = self.tokens;
        let mut section = ImageSection {
            zoom: f64::from(slot.zoom),
            pan_x: f64::from(slot.pan_x),
            pan_y: f64::from(slot.pan_y),
        };
        image_section_controls(ui, &t, &mut section, slot.fit == ImageFit::Fit).then_some(
            ZineCommand::UpdateSlotCrop {
                spread_index: self.active_spread,
                slot_id: slot.id,
                fit: slot.fit,
                pan_x: section.pan_x as f32,
                pan_y: section.pan_y as f32,
                zoom: section.zoom as f32,
                rotation_quarter_turns: slot.rotation_quarter_turns,
                flip_horizontal: slot.flip_horizontal,
                flip_vertical: slot.flip_vertical,
            },
        )
    }

    /// Position picker of a fitted photo in its slot (align popup and context menu).
    fn draw_frame_align(
        &self,
        ui: &mut Ui,
        slot: &ImageSlot,
        as_menu: bool,
    ) -> Option<ZineCommand> {
        let t = self.tokens;
        let mut align = slot.align;
        let enabled = slot.fit == ImageFit::Fit;
        let changed = if as_menu {
            frame_align_menu(ui, &t, &mut align, enabled)
        } else {
            frame_align_controls(ui, &t, &mut align, enabled)
        };
        changed.then_some(ZineCommand::SetSlotAlign {
            spread_index: self.active_spread,
            slot_id: slot.id,
            align,
        })
    }

    /// Action strip above the canvas, always the same height: the format bar while a text box
    /// is edited, the image actions while an image frame is selected, otherwise empty.
    /// Format bar of the edited text box in the action strip: its style (with *Update style* /
    /// *Reset* when it deviates) and its format.
    fn draw_text_format_strip(&mut self, ui: &mut Ui, slot: &lumazine_doc::TextSlot) {
        let t = self.tokens;
        // Size *fit to frame* gives, from the text box as last drawn.
        let fitted = slot
            .auto_fit
            .then(|| self.text_textures.get(&slot.id).map(|c| c.style.size_pt))
            .flatten();
        let mut format = kit_format(&slot.format());
        let changed = ui
            .horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                self.text_style_controls(ui, slot);
                text_format_bar(ui, &t, &mut format, fitted, &mut self.recent_fonts)
            })
            .inner;
        if changed {
            self.save_recent_fonts();
            self.run_cmd(ZineCommand::SetTextSlotFormat {
                spread_index: self.active_spread,
                slot_id: slot.id,
                format: doc_format(&format),
            });
        }
    }

    /// Style choice of a text box, with *+* and the buttons *Update style* and *Reset* when the
    /// box deviates from its style.
    fn text_style_controls(&mut self, ui: &mut Ui, slot: &lumazine_doc::TextSlot) {
        let project = &self.session.project;
        let current = slot.style.and_then(|id| project.text_style(id)).cloned();
        let deviates = project.text_slot_deviates(slot);
        let styles = project.text_styles.clone();
        let mut label = current
            .as_ref()
            .map_or_else(|| "—".to_string(), style_label);
        if deviates {
            label.push_str(" +");
        }
        let mut cmd = None;
        bar_group(ui, |ui| {
            egui::ComboBox::from_id_salt("text_slot_style")
                .selected_text(label)
                .width(120.0)
                .height(400.0)
                .show_ui(ui, |ui| {
                    for style in &styles {
                        if ui
                            .selectable_label(slot.style == Some(style.id), style_label(style))
                            .clicked()
                        {
                            cmd = Some(ZineCommand::SetTextSlotStyle {
                                spread_index: self.active_spread,
                                slot_id: slot.id,
                                style: style.id,
                            });
                        }
                    }
                    ui.separator();
                    // The text deviates from its style (+): take it into the style, or back.
                    if let Some(style) = current.as_ref().filter(|_| deviates) {
                        if ui
                            .button(tr!("Update style from this text"))
                            .on_hover_text(tr!(
                                "All text boxes with this style follow, except where they deviate themselves."
                            ))
                            .clicked()
                        {
                            cmd = Some(ZineCommand::UpdateTextStyle {
                                style: style.id,
                                format: slot.format(),
                            });
                        }
                        if ui.button(tr!("Reset text to style")).clicked() {
                            cmd = Some(ZineCommand::SetTextSlotStyle {
                                spread_index: self.active_spread,
                                slot_id: slot.id,
                                style: style.id,
                            });
                        }
                    }
                    if ui.button(tr!("➕ New style from this text")).clicked() {
                        cmd = Some(ZineCommand::AddTextStyle {
                            name: new_style_name(&styles),
                            format: slot.format(),
                            assign_to: Some((self.active_spread, slot.id)),
                        });
                    }
                })
                .response
                .on_hover_text(if deviates {
                    tr!("Format style – the text deviates from it (+)")
                } else {
                    tr!("Format style")
                });
        });
        if let Some(cmd) = cmd {
            let new_style = matches!(cmd, ZineCommand::AddTextStyle { .. });
            self.run_cmd(cmd);
            if new_style {
                self.select_text_style(self.session.project.text_styles.last().map(|s| s.id));
            }
        }
    }

    /// Saves the settings when the list of recent fonts changed.
    fn save_recent_fonts(&mut self) {
        if self.recent_fonts != self.recent_fonts_saved {
            self.recent_fonts_saved = self.recent_fonts.clone();
            self.save_user_settings();
        }
    }

    /// Chooses the style shown in the layout dock.
    fn select_text_style(&mut self, id: Option<TextStyleId>) {
        self.selected_text_style = id;
        self.text_style_name = id
            .and_then(|id| self.session.project.text_style(id))
            .map(style_label)
            .unwrap_or_default();
    }

    /// Layout dock: the project's format styles – choose, rename, edit, add, delete.
    fn ui_section_text_styles(&mut self, ui: &mut Ui) {
        let t = self.tokens;
        let styles = self.session.project.text_styles.clone();
        if self
            .selected_text_style
            .is_some_and(|id| !styles.iter().any(|s| s.id == id))
        {
            self.select_text_style(None);
        }
        let uses: Vec<usize> = styles
            .iter()
            .map(|style| {
                self.session
                    .project
                    .spreads
                    .iter()
                    .flat_map(|s| &s.text_slots)
                    .filter(|t| t.style == Some(style.id))
                    .count()
            })
            .collect();
        // List: one full-width row per style, name left, number of text boxes right.
        for (style, n) in styles.iter().zip(uses) {
            let selected = self.selected_text_style == Some(style.id);
            if style_list_row(ui, &t, &style_label(style), n, selected).clicked() {
                self.select_text_style((!selected).then_some(style.id));
            }
        }
        ui.add_space(4.0);
        let selected_style = self
            .selected_text_style
            .and_then(|id| styles.iter().find(|s| s.id == id))
            .cloned();
        ui.horizontal(|ui| {
            if ui.button(tr!("➕ New style")).clicked() {
                let format = selected_style
                    .as_ref()
                    .or_else(|| styles.first())
                    .map(|s| s.format.clone())
                    .unwrap_or_else(|| {
                        TextSlotFormat::for_role(lumazine_doc::TextSlotRole::Caption)
                    });
                self.run_cmd(ZineCommand::AddTextStyle {
                    name: new_style_name(&styles),
                    format,
                    assign_to: None,
                });
                self.select_text_style(self.session.project.text_styles.last().map(|s| s.id));
            }
            let can_delete = selected_style.is_some() && styles.len() > 1;
            if ui
                .add_enabled(can_delete, egui::Button::new(tr!("🗑 Delete style")))
                .on_hover_text(tr!(
                    "Text boxes with this style keep their look and get Body text."
                ))
                .clicked()
                && let Some(style) = &selected_style
            {
                self.run_cmd(ZineCommand::RemoveTextStyle(style.id));
                self.select_text_style(None);
            }
        });

        let Some(style) = selected_style else {
            ui.add_space(4.0);
            ui.label(
                RichText::new(tr!(
                    "Choose a style to edit it. Text boxes with the style follow, except where they deviate (+)."
                ))
                .color(t.text_dim),
            );
            return;
        };
        ui.add_space(6.0);
        let mut format = kit_format(&style.format);
        let mut changed = false;
        card_frame(&t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Grid::new(("text_style_grid", style.id))
                .num_columns(2)
                .spacing(Vec2::new(8.0, 6.0))
                .show(ui, |ui| {
                    ui.label(tr!("Name:"));
                    let name = ui.add(
                        egui::TextEdit::singleline(&mut self.text_style_name)
                            .hint_text(tr!("Style name"))
                            .desired_width(f32::INFINITY),
                    );
                    ui.end_row();
                    let new_name = self.text_style_name.trim().to_string();
                    if name.lost_focus() && !new_name.is_empty() && new_name != style_label(&style)
                    {
                        self.run_cmd(ZineCommand::RenameTextStyle {
                            style: style.id,
                            name: new_name,
                        });
                    }
                    changed =
                        text_format_grid_rows(ui, &t, &mut format, None, &mut self.recent_fonts);
                });
        });
        if changed {
            self.save_recent_fonts();
            self.run_cmd(ZineCommand::UpdateTextStyle {
                style: style.id,
                format: doc_format(&format),
            });
        }
    }

    fn draw_canvas_top_action_strip(&mut self, ui: &mut Ui) {
        let t = self.tokens;
        let crop_popup_id = ui.make_persistent_id("frame_crop_popup");
        let align_popup_id = ui.make_persistent_id("frame_align_popup");
        let text_slot = self.editing_text_slot.and_then(|id| {
            self.session
                .project
                .spreads
                .get(self.active_spread)
                .and_then(|s| s.find_text_slot(id))
                .cloned()
        });
        if text_slot.is_some() || self.selected_image_slot.is_none() {
            // The image popups belong to the image actions.
            if ui.memory(|m| m.is_popup_open(crop_popup_id) || m.is_popup_open(align_popup_id)) {
                ui.memory_mut(|m| m.close_popup());
            }
        }
        if let Some(slot) = text_slot {
            self.draw_text_format_strip(ui, &slot);
            return;
        }
        if self.selected_image_slot.is_none() {
            return;
        }

        let active_slot = self.selected_image_slot.and_then(|id| {
            self.session
                .project
                .spreads
                .get(self.active_spread)
                .and_then(|s| s.find_image_slot(id))
                .cloned()
        });
        let enabled = active_slot.as_ref().is_some_and(|s| s.asset_id.is_some());

        // `scope`, not `horizontal`: the strip panel is already a centered row, and a nested
        // horizontal layout would make the strip a little taller than with text or empty frames.
        ui.scope(|ui| {
            let state = ImageActionState {
                enabled,
                fit: active_slot.as_ref().is_some_and(|s| {
                    s.asset_id.is_some() && s.fit == ImageFit::Fit && (s.zoom - 1.0).abs() < 0.01
                }),
                fill: active_slot.as_ref().is_some_and(|s| {
                    s.asset_id.is_some() && s.fit == ImageFit::Fill && (s.zoom - 1.0).abs() < 0.01
                }),
                flip_horizontal: active_slot.as_ref().is_some_and(|s| s.flip_horizontal),
                flip_vertical: active_slot.as_ref().is_some_and(|s| s.flip_vertical),
                // No source crop: the crop icon opens zoom/pan of the frame (popup below).
                crop: true,
                crop_active: ui.memory(|m| m.is_popup_open(crop_popup_id)),
                align: true,
                align_active: ui.memory(|m| m.is_popup_open(align_popup_id)),
            };
            let out = image_action_strip(ui, &t, state);
            if !enabled {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr!(
                        "Empty frame: drop a photo in, or double-click / type for text"
                    ))
                    .color(t.text_dim),
                );
            }
            let action = out.action;
            if let (Some(r), Some(s)) = (out.crop_response.as_ref(), active_slot.as_ref()) {
                if !enabled {
                    if ui.memory(|m| m.is_popup_open(crop_popup_id)) {
                        ui.memory_mut(|m| m.close_popup());
                    }
                } else if let Some(Some(cmd)) = egui::popup_below_widget(
                    ui,
                    crop_popup_id,
                    r,
                    egui::PopupCloseBehavior::CloseOnClickOutside,
                    |ui| self.draw_frame_crop_popup(ui, s),
                ) {
                    self.run_cmd(cmd);
                }
            }
            if let (Some(r), Some(s)) = (out.align_response.as_ref(), active_slot.as_ref())
                && enabled
                && let Some(Some(cmd)) = egui::popup_below_widget(
                    ui,
                    align_popup_id,
                    r,
                    egui::PopupCloseBehavior::CloseOnClickOutside,
                    |ui| self.draw_frame_align(ui, s, false),
                )
            {
                self.run_cmd(cmd);
            }
            if let (Some(action), Some(s)) = (action, active_slot.as_ref()) {
                let spread_index = self.active_spread;
                let crop =
                    |fit, pan_x, pan_y, zoom, rot, flip_h, flip_v| ZineCommand::UpdateSlotCrop {
                        spread_index,
                        slot_id: s.id,
                        fit,
                        pan_x,
                        pan_y,
                        zoom,
                        rotation_quarter_turns: rot,
                        flip_horizontal: flip_h,
                        flip_vertical: flip_v,
                    };
                let (rot, fh, fv) = (s.rotation_quarter_turns, s.flip_horizontal, s.flip_vertical);
                let cmd = match action {
                    ImageAction::Fit => Some(crop(ImageFit::Fit, 0.0, 0.0, 1.0, rot, fh, fv)),
                    ImageAction::Fill => Some(crop(ImageFit::Fill, 0.0, 0.0, 1.0, rot, fh, fv)),
                    ImageAction::RotateLeft => {
                        Some(crop(s.fit, s.pan_x, s.pan_y, s.zoom, (rot + 3) % 4, fh, fv))
                    }
                    ImageAction::RotateRight => {
                        Some(crop(s.fit, s.pan_x, s.pan_y, s.zoom, (rot + 1) % 4, fh, fv))
                    }
                    ImageAction::FlipHorizontal => {
                        Some(crop(s.fit, s.pan_x, s.pan_y, s.zoom, rot, !fh, fv))
                    }
                    ImageAction::FlipVertical => {
                        Some(crop(s.fit, s.pan_x, s.pan_y, s.zoom, rot, fh, !fv))
                    }
                    ImageAction::Crop => {
                        ui.memory_mut(|m| m.toggle_popup(crop_popup_id));
                        None
                    }
                    ImageAction::Align => {
                        ui.memory_mut(|m| m.toggle_popup(align_popup_id));
                        None
                    }
                    ImageAction::RemoveFromFrame => Some(ZineCommand::AssignPhoto {
                        spread_index,
                        slot_id: s.id,
                        asset_id: None,
                    }),
                };
                if let Some(cmd) = cmd {
                    self.run_cmd(cmd);
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let fit = self.session.project.sheet_fit_report();
                if !fit.fits_on_sheet {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "⚠ {}: +{}×+{} mm",
                                tr!("Exceeds sheet"),
                                fmt_mm(fit.missing_width_mm),
                                fmt_mm(fit.missing_height_mm)
                            ))
                            .small()
                            .color(t.danger),
                        )
                        .truncate(),
                    );
                } else if self.canvas_mode == CanvasMode::SpreadEditor
                    && self.session.project.is_center_spread(self.active_spread)
                {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr!("★ Center Spread — Gutter-crossing layouts allowed"))
                                .small()
                                .color(t.success),
                        )
                        .truncate(),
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

        if self.dock.right_collapsed {
            let (tip, badge) = if self.dock.right_pool() {
                (
                    tr!("Expand right dock (print settings & image pool) (F10)"),
                    "◀\n\n⚙\n\n🖼",
                )
            } else {
                (tr!("Expand print settings (F10)"), "◀\n\n⚙")
            };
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
                        badge,
                        FontId::proportional(12.0),
                        if resp.hovered() { t.accent } else { t.text_dim },
                    );
                    if resp.clicked() {
                        self.dock.right_collapsed = false;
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
                let panel_rect = ui.max_rect().expand(10.0);
                let info = self.dock_info();
                let mut dock = self.dock;
                let out =
                    right_dock_header(ui, &t, &mut dock, &info, tr!("⚙ Settings"), panel_rect);
                self.dock = dock;
                self.apply_dock_output(out);
                if self.dock.right_shows_pool() {
                    self.draw_filmstrip_contents(ui, false);
                    self.last_pool_rect = panel_rect;
                    return;
                }
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Format,
                        RichText::new(tr!("Format")).strong(),
                    );
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Layout,
                        RichText::new(tr!("Layout")).strong(),
                    );
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Output,
                        RichText::new(tr!("Output")).strong(),
                    );
                });
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| match self.settings_tab {
                    SettingsTab::Format => {
                        self.draw_dock_section(
                            ui,
                            "format",
                            tr!("Paper Format & 3-Layer Geometry"),
                            true,
                            false,
                            Self::ui_section_format,
                        );
                    }
                    SettingsTab::Layout => {
                        self.draw_dock_section(
                            ui,
                            "page_layouts",
                            tr!("Page layouts"),
                            true,
                            true,
                            Self::ui_section_page_layouts,
                        );
                        self.draw_dock_section(
                            ui,
                            "layout",
                            tr!("Page & Parametric Grid"),
                            true,
                            true,
                            Self::ui_section_layout,
                        );
                        self.draw_dock_section(
                            ui,
                            "text_styles",
                            tr!("Text styles"),
                            true,
                            false,
                            Self::ui_section_text_styles,
                        );
                    }
                    SettingsTab::Output => {
                        self.draw_dock_section(
                            ui,
                            "print",
                            tr!("Printer, Paper & Manual Duplex"),
                            true,
                            true,
                            Self::ui_section_print_and_duplex,
                        );
                        self.draw_dock_section(
                            ui,
                            "export_pdf",
                            tr!("Export & Print-on-Demand (PDF)"),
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
        // Screenshot of the text styles: the other sections folded, so they are in view.
        let force_open = self
            .dev_shot
            .as_ref()
            .is_some_and(|s| s.scene == DevShotScene::Styles)
            .then_some(id_salt == "text_styles");
        dock_section(
            ui,
            &t,
            id_salt,
            title,
            default_open,
            force_open,
            with_separator,
            |ui| add_body(self, ui),
        );
    }

    fn ui_section_format(&mut self, ui: &mut Ui) {
        let t = self.tokens;

        ui.horizontal(|ui| {
            ui.label(tr!("Title:"));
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
                    egui::Button::new(RichText::new(p.label).small().strong().color(t.accent_text))
                        .fill(t.accent)
                } else {
                    egui::Button::new(RichText::new(p.label).small().color(t.text)).fill(t.field)
                };
                if ui.add(btn).clicked()
                    && let Ok(g) = ZineGeometry::new(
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
                    )
                {
                    self.run_cmd(ZineCommand::SetGeometry(g));
                }
            }
            if !matched_any {
                ui.add_enabled(
                    false,
                    egui::Button::new(
                        RichText::new(tr!("Custom"))
                            .small()
                            .strong()
                            .color(t.accent_text),
                    )
                    .fill(t.accent),
                );
            }
        });

        ui.add_space(4.0);
        let mut geom = self.session.project.geometry.clone();
        let mut changed = false;
        egui::Grid::new("geom_grid").num_columns(2).show(ui, |ui| {
            ui.label(tr!("1. Sheet:"));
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

            ui.label(tr!("2. Trim:"));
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

            ui.label(tr!("3. Bleed:"));
            changed |= add_length_drag(ui, &mut geom.bleed_mm, 0.0..=15.0, 0.25, "", MM).changed();
            ui.end_row();

            ui.label(tr!("Printer margin:"));
            changed |= add_length_drag(ui, &mut geom.printer_margin_mm, 0.0..=20.0, 0.25, "", MM)
                .changed();
            ui.end_row();
        });
        if changed {
            self.run_cmd(ZineCommand::SetGeometry(geom));
        }

        let fit = self.session.project.sheet_fit_report();
        ui.add_space(4.0);
        card_frame(&t).show(ui, |ui| {
            if fit.fits_on_sheet {
                ui.label(
                    RichText::new(tr!("✓ Fits on physical sheet"))
                        .color(t.success)
                        .strong(),
                );
                ui.label(
                    RichText::new(format!(
                        "{}: X = {} mm | Y = {} mm",
                        tr!("Free margin"),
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
                        tr!("Exceeds sheet"),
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
            ui.label(tr!("Marks:"));
            egui::ComboBox::from_id_salt("mark_mode_cb")
                .selected_text(match mark_mode {
                    MarkMode::CropAndFoldMarks => tr!("Crop & Fold"),
                    MarkMode::FoldMarksOnly => tr!("Fold Only"),
                    MarkMode::Off => tr!("Off"),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut mark_mode,
                        MarkMode::CropAndFoldMarks,
                        tr!("Crop & Fold"),
                    );
                    ui.selectable_value(&mut mark_mode, MarkMode::FoldMarksOnly, tr!("Fold Only"));
                    ui.selectable_value(&mut mark_mode, MarkMode::Off, tr!("Off"));
                });
        });
        if mark_mode != self.session.project.print_setup.mark_mode {
            self.run_cmd(ZineCommand::SetMarkMode(mark_mode));
        }

        let mut rule = self.session.project.gutter_rule;
        ui.horizontal(|ui| {
            ui.label(tr!("Gutter rule:"));
            egui::ComboBox::from_id_salt("gutter_rule_cb")
                .selected_text(match rule {
                    GutterRule::OnlyCenterSpread => tr!("Only Center"),
                    GutterRule::AllSpreads => tr!("All Spreads"),
                    GutterRule::Never => tr!("Never"),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut rule,
                        GutterRule::OnlyCenterSpread,
                        tr!("Only Center"),
                    );
                    ui.selectable_value(&mut rule, GutterRule::AllSpreads, tr!("All Spreads"));
                    ui.selectable_value(&mut rule, GutterRule::Never, tr!("Never"));
                });
        });
        if rule != self.session.project.gutter_rule {
            self.run_cmd(ZineCommand::SetGutterRule(rule));
        }
    }

    /// Page layouts: previews of the built-in layouts for the active page (chosen by clicking a
    /// half of the spread); a click applies one. Full-spread layouts where the gutter rule allows.
    fn ui_section_page_layouts(&mut self, ui: &mut Ui) {
        let t = self.tokens;
        let project = &self.session.project;
        let spread_index = self.active_spread;
        let Some(spread) = project.spreads.get(spread_index) else {
            return;
        };
        let side = self.active_page_side;
        let (page_no, side_label) = match side {
            PageSide::Left => (spread.left_page_number, tr!("left")),
            PageSide::Right => (spread.right_page_number, tr!("right")),
        };
        let current = match side {
            PageSide::Left => spread.left_layout.clone(),
            PageSide::Right => spread.right_layout.clone(),
        };
        let both_spread = spread.left_layout.is_some() && spread.left_layout == spread.right_layout;
        let spread_allowed = is_gutter_crossing_allowed(project, spread_index);

        ui.label(RichText::new(format!("{} {page_no} ({side_label})", tr!("Page"))).strong());
        ui.label(
            RichText::new(tr!("Click a half of the spread to choose the page."))
                .small()
                .color(t.text_dim),
        );
        ui.add_space(4.0);

        let mut apply = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for tmpl in BuiltinTemplate::ALL
                .into_iter()
                .filter(|t| !t.is_full_spread())
            {
                let selected = current.as_deref() == Some(tmpl.id());
                if self.layout_preview(ui, tmpl, side, selected).clicked() {
                    apply = Some(tmpl);
                }
            }
        });
        if spread_allowed {
            ui.add_space(6.0);
            ui.label(RichText::new(tr!("Spread")).strong());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for tmpl in BuiltinTemplate::ALL
                    .into_iter()
                    .filter(|t| t.is_full_spread())
                {
                    let selected = both_spread && current.as_deref() == Some(tmpl.id());
                    if self.layout_preview(ui, tmpl, side, selected).clicked() {
                        apply = Some(tmpl);
                    }
                }
            });
        }
        if let Some(template) = apply {
            if template.is_full_spread() {
                self.run_cmd(ZineCommand::ApplySpreadTemplate {
                    spread_index,
                    template,
                });
            } else {
                self.run_cmd(ZineCommand::ApplyPageTemplate {
                    spread_index,
                    side,
                    template,
                });
            }
            self.editing_text_slot = None;
            self.selected_image_slot = None;
        }
    }

    /// Preview of one layout: the page (or spread) with its image frames filled and its text
    /// frames as lines, in the project's page format, grid and margins.
    fn layout_preview(
        &self,
        ui: &mut Ui,
        template: BuiltinTemplate,
        side: PageSide,
        selected: bool,
    ) -> egui::Response {
        let t = self.tokens;
        let project = &self.session.project;
        let geom = &project.geometry;
        let trim_w = geom.trim_size.width_mm.max(1.0) as f32;
        let trim_h = geom.trim_size.height_mm.max(1.0) as f32;
        let spread = template.is_full_spread();
        let pages = if spread { 2.0 } else { 1.0 };
        let height = 58.0;
        let scale = height / trim_h;
        let size = Vec2::new(trim_w * pages * scale, height);
        let (rect, resp) = ui.allocate_exact_size(size + Vec2::splat(6.0), Sense::click());
        let resp = resp
            .on_hover_text(layout_name(template))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let p = ui.painter();
        let page = Rect::from_center_size(rect.center(), size);
        if selected || resp.hovered() {
            let (fill, border, _) = t.toggle_colors(selected, resp.hovered(), true);
            p.rect(
                rect,
                CornerRadius::same(3),
                fill,
                Stroke::new(1.0_f32, border),
                StrokeKind::Inside,
            );
        }
        p.rect_filled(page, CornerRadius::ZERO, Color32::from_gray(246));
        let x_off = if !spread && side == PageSide::Right {
            trim_w
        } else {
            0.0
        };
        let to_screen = |r: lumaprint_geom::RectMm| {
            Rect::from_min_size(
                page.min + Vec2::new((r.x_mm as f32 - x_off) * scale, r.y_mm as f32 * scale),
                Vec2::new(r.width_mm as f32 * scale, r.height_mm as f32 * scale),
            )
            .intersect(page)
        };
        let margins = project.effective_margins(self.active_spread);
        let (cols, rows) = (project.page_grid_cols, project.page_grid_rows);
        let frames = layout_frames(template, cols, rows, side);
        for (grid, bleed) in frames.images {
            let r = to_screen(project_grid_rect_mm(grid, bleed, geom, margins, cols, rows));
            p.rect_filled(r, CornerRadius::ZERO, Color32::from_gray(178));
        }
        for grid in frames.texts {
            let r = to_screen(project_grid_rect_mm(
                grid,
                BleedEdges::NONE,
                geom,
                margins,
                cols,
                rows,
            ));
            // Two short lines of "text".
            let ink = Stroke::new(1.2_f32, Color32::from_gray(60));
            let y = r.top() + (r.height() * 0.35).max(1.5);
            p.hline(r.left()..=r.right(), y, ink);
            if r.height() > 5.0 {
                p.hline(r.left()..=r.left() + r.width() * 0.6, y + 3.0, ink);
            }
        }
        if spread {
            let x = page.center().x;
            p.vline(
                x,
                page.y_range(),
                Stroke::new(0.5_f32, Color32::from_gray(190)),
            );
        }
        p.rect_stroke(
            page,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, t.field_border),
            StrokeKind::Outside,
        );
        resp
    }

    fn ui_section_layout(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        let mut m = self.session.project.default_margins;
        let mut changed = false;
        egui::Grid::new("margins_grid")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(tr!("Outer:"));
                changed |= add_length_slider(ui, &mut m.outer_mm, 0.0..=40.0, MM).changed();
                ui.end_row();
                ui.label(tr!("Gutter:"));
                changed |= add_length_slider(ui, &mut m.inner_gutter_mm, 0.0..=40.0, MM).changed();
                ui.end_row();
                ui.label(tr!("Top:"));
                changed |= add_length_slider(ui, &mut m.top_mm, 0.0..=40.0, MM).changed();
                ui.end_row();
                ui.label(tr!("Bottom:"));
                changed |= add_length_slider(ui, &mut m.bottom_mm, 0.0..=50.0, MM).changed();
                ui.end_row();
                ui.label(tr!("Gap:"));
                changed |= add_length_slider(ui, &mut m.cell_gap_mm, 0.0..=15.0, MM).changed();
                ui.end_row();
            });
        if changed {
            self.run_cmd(ZineCommand::SetDefaultMargins(m));
        }
    }

    fn ui_section_print_and_duplex(&mut self, ui: &mut Ui) {
        let t = self.tokens;
        let inner = self.session.project.print_setup.inner_paper.clone();
        let has_cover = self.session.project.print_setup.cover_paper.is_some();

        ui.label(
            RichText::new(if has_cover {
                tr!("Inner paper")
            } else {
                tr!("Paper")
            })
            .strong(),
        );
        if let Some(next) = self.paper_settings_card(ui, &t, "inner_paper", &inner) {
            self.run_cmd(ZineCommand::SetInnerPaper(next));
        }

        ui.add_space(6.0);
        let mut separate = has_cover;
        if ui
            .checkbox(&mut separate, tr!("Separate cover paper"))
            .on_hover_text(tr!(
                "The cover sheet is printed on its own paper, with its own printer settings and ICC profile."
            ))
            .changed()
        {
            let next_cover = separate.then(|| PaperProfile {
                name: String::from("Cover Fine Art"),
                ..inner.clone()
            });
            self.run_cmd(ZineCommand::SetCoverPaper(next_cover));
        }
        if let Some(cover) = self.session.project.print_setup.cover_paper.clone() {
            ui.label(RichText::new(tr!("Cover paper")).strong());
            if let Some(next) = self.paper_settings_card(ui, &t, "cover_paper", &cover) {
                self.run_cmd(ZineCommand::SetCoverPaper(Some(next)));
            }
        }

        ui.add_space(6.0);
        let inner = self.session.project.print_setup.inner_paper.clone();
        let (x, y) = self.session.duplex_offset_for(&inner);
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("Duplex offset:"));
            ui.label(
                RichText::new(format!("X {x:+.1} mm · Y {y:+.1} mm")).color(self.tokens.text_dim),
            );
            if ui
                .small_button(tr!("🎯 Calibrate…"))
                .on_hover_text(tr!("Settings → Duplex calibration: print the calibration sheet and keep the offset per printer and paper size."))
                .clicked()
            {
                self.show_duplex_calibration = true;
            }
        });
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.session.project.print_setup.duplex_flip,
                DuplexFlip::ShortEdge,
                tr!("Short Edge"),
            );
            ui.selectable_value(
                &mut self.session.project.print_setup.duplex_flip,
                DuplexFlip::LongEdge,
                tr!("Long Edge (180°)"),
            );
        });
        ui.checkbox(
            &mut self.session.project.print_setup.reverse_back_pass_order,
            tr!("Reverse back pass order"),
        );

        ui.add_space(4.0);
        if let Ok(passes) = build_print_passes(&self.session.project) {
            for pass in passes {
                let label = match pass.kind {
                    PrintPassKind::CoverFront => {
                        tr!("1. Print Cover Front")
                    }
                    PrintPassKind::CoverBack => {
                        tr!("2. Print Cover Back")
                    }
                    PrintPassKind::InnerFronts => {
                        tr!("3. Print Inner Fronts")
                    }
                    PrintPassKind::InnerBacks => {
                        tr!("4. Print Inner Backs")
                    }
                };
                if ui
                    .button(format!("{label} ({})", pass.sheet_sides.len()))
                    .clicked()
                {
                    let kind = pass.kind;
                    let label = label.to_string();
                    self.run_busy(move |app| {
                        app.print_status =
                            Some(match app.session.execute_print_pass(kind, false) {
                                Ok(jobs) => (format!("{label}: {}", jobs.join(", ")), false),
                                Err(e) => (format!("{}: {e}", tr!("Print error")), true),
                            });
                    });
                }
            }
        }
        if let Some((text, failed)) = &self.print_status {
            ui.add_space(4.0);
            let t = self.tokens;
            ui.label(RichText::new(text).color(if *failed { t.danger } else { t.text_dim }));
        }
    }

    /// *Settings → Duplex calibration*: prints the calibration sheet on the inner (or cover)
    /// paper and keeps the measured offset per printer and paper size in the settings.
    fn duplex_calibration_window(&mut self, ctx: &Context) {
        let t = self.tokens;
        let mut open = true;
        egui::Window::new(tr!("Duplex calibration"))
            .id(egui::Id::new("duplex_calibration_window"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_width(470.0)
            .show(ctx, |ui| {
                ui.set_max_width(470.0);
                ui.label(
                    RichText::new(tr!("With manual duplex the back must land exactly on the front. Calibrate once per printer and paper size: the offset is kept in the settings and used by every zine printed on them."))
                        .color(t.text_dim),
                );
                ui.add_space(8.0);

                let has_cover = self.session.project.print_setup.cover_paper.is_some();
                if !has_cover {
                    self.calibration_cover = false;
                }
                let paper = self
                    .session
                    .project
                    .print_setup
                    .paper_for_sheet(self.calibration_cover)
                    .clone();
                let (printer, size) = self.session.duplex_offset_key(&paper);
                let printer_label = self
                    .session
                    .printers
                    .iter()
                    .find(|p| p.queue_name == printer)
                    .map_or_else(|| printer.clone(), |p| p.display_name.clone());
                let size_label = self
                    .session
                    .sheet_page_size(&paper)
                    .map_or_else(|| size.clone(), |(_, label)| label);
                let mut offset = self.session.duplex_offset_for(&paper);
                let mut offset_changed = false;

                egui::Grid::new("duplex_calibration_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .min_col_width(110.0)
                    .show(ui, |ui| {
                        if has_cover {
                            ui.label(RichText::new(tr!("Paper:")).color(t.text_dim));
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut self.calibration_cover,
                                    false,
                                    tr!("Inner paper"),
                                );
                                ui.selectable_value(
                                    &mut self.calibration_cover,
                                    true,
                                    tr!("Cover paper"),
                                );
                            });
                            ui.end_row();
                        }
                        ui.label(RichText::new(tr!("Printer:")).color(t.text_dim));
                        ui.label(if printer.trim().is_empty() {
                            tr!("None").to_string()
                        } else {
                            printer_label
                        });
                        ui.end_row();
                        ui.label(RichText::new(tr!("Paper size:")).color(t.text_dim));
                        ui.label(size_label);
                        ui.end_row();
                        ui.label(RichText::new(tr!("Turn over:")).color(t.text_dim));
                        ui.label(match self.session.project.print_setup.duplex_flip {
                            DuplexFlip::ShortEdge => tr!("Short Edge"),
                            DuplexFlip::LongEdge => tr!("Long Edge (180°)"),
                        })
                        .on_hover_text(tr!("Set in the Output tab."));
                        ui.end_row();
                        ui.label(RichText::new(tr!("Duplex offset:")).color(t.text_dim));
                        ui.horizontal(|ui| {
                            offset_changed |=
                                add_length_drag(ui, &mut offset.0, -10.0..=10.0, 0.1, "X ", MM)
                                    .changed();
                            offset_changed |=
                                add_length_drag(ui, &mut offset.1, -10.0..=10.0, 0.1, "Y ", MM)
                                    .changed();
                        });
                        ui.end_row();
                    });
                if offset_changed && !printer.trim().is_empty() {
                    set_duplex_offset(&mut self.duplex_offsets, &printer, &size, offset);
                    self.save_user_settings();
                }

                ui.add_space(10.0);
                ui.label(RichText::new(tr!("Steps")).strong());
                for step in [
                    tr!("1. Print side 1 and let it dry."),
                    tr!("2. Turn the sheet over as for the back sides and put it back in."),
                    tr!("3. Print side 2."),
                    tr!("4. Hold the sheet against the light, read the offset at the centre cross and correct X / Y above. Repeat with a new sheet until the crosses meet."),
                ] {
                    ui.label(step);
                }
                ui.add_space(6.0);
                let can_print = !printer.trim().is_empty();
                ui.horizontal(|ui| {
                    let cover = self.calibration_cover;
                    for (is_back, label) in
                        [(false, tr!("🖨 Print side 1")), (true, tr!("🖨 Print side 2"))]
                    {
                        if ui.add_enabled(can_print, egui::Button::new(label)).clicked() {
                            self.run_busy(move |app| {
                                app.calibration_status = Some(
                                    match app.session.print_duplex_calibration(is_back, cover, false)
                                    {
                                        Ok(job) => (format!("{label}: {job}"), false),
                                        Err(e) => (format!("{}: {e}", tr!("Print error")), true),
                                    },
                                );
                            });
                        }
                    }
                    if ui
                        .button(tr!("💾 Export as PNG…"))
                        .on_hover_text(tr!("Saves both sides as PNG files (inner paper)."))
                        .clicked()
                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                    {
                        self.run_busy(move |app| {
                            app.calibration_status = Some(
                                match app.session.export_duplex_calibration_sheets(&dir, 360) {
                                    Ok((f, _)) => (
                                        tr!("Saved to {dir}", dir = f.parent().unwrap_or(&f).display()),
                                        false,
                                    ),
                                    Err(e) => (format!("{}: {e}", tr!("Export error")), true),
                                },
                            );
                        });
                    }
                });
                if !can_print {
                    ui.label(
                        RichText::new(tr!("Choose a printer for this paper in the Output tab."))
                            .color(t.danger),
                    );
                }
                if let Some((text, failed)) = &self.calibration_status {
                    ui.label(RichText::new(text).color(if *failed { t.danger } else { t.text_dim }));
                }

                if !self.duplex_offsets.is_empty() {
                    ui.add_space(8.0);
                    egui::CollapsingHeader::new(tr!(
                        "Saved offsets ({count})",
                        count = self.duplex_offsets.len()
                    ))
                    .id_salt("saved_duplex_offsets")
                    .show(ui, |ui| {
                        let mut remove = None;
                        let mut changed = false;
                        egui::Grid::new("saved_duplex_offsets_grid")
                            .num_columns(4)
                            .spacing([10.0, 6.0])
                            .show(ui, |ui| {
                                for (i, entry) in self.duplex_offsets.iter_mut().enumerate() {
                                    ui.label(truncate_label(&entry.printer, 26));
                                    ui.label(&entry.paper_size);
                                    ui.horizontal(|ui| {
                                        changed |= add_length_drag(
                                            ui,
                                            &mut entry.offset_mm.0,
                                            -10.0..=10.0,
                                            0.1,
                                            "X ",
                                            MM,
                                        )
                                        .changed();
                                        changed |= add_length_drag(
                                            ui,
                                            &mut entry.offset_mm.1,
                                            -10.0..=10.0,
                                            0.1,
                                            "Y ",
                                            MM,
                                        )
                                        .changed();
                                    });
                                    if ui
                                        .small_button("🗑")
                                        .on_hover_text(tr!("Remove"))
                                        .clicked()
                                    {
                                        remove = Some(i);
                                    }
                                    ui.end_row();
                                }
                            });
                        if let Some(i) = remove {
                            self.duplex_offsets.remove(i);
                            changed = true;
                        }
                        if changed {
                            self.save_user_settings();
                        }
                    });
                }
            });
        if !open {
            self.show_duplex_calibration = false;
        }
    }

    /// One paper in a card: the shared printer settings section (paper size from the sheet), ICC
    /// profile and rendering intent. Returns the changed paper.
    fn paper_settings_card(
        &mut self,
        ui: &mut Ui,
        t: &Tokens,
        id_salt: &'static str,
        paper: &PaperProfile,
    ) -> Option<PaperProfile> {
        let mut next = None;
        let settings = paper.printer_settings();
        let borderless = self.session.project.geometry.printer_margin_mm <= 0.01;
        let size = self
            .session
            .sheet_page_size(paper)
            .map_or_else(|| paper.cups_page_size.clone(), |(_, label)| label);
        let fixed = if borderless {
            format!("{size} · {}", tr!("borderless"))
        } else {
            size
        };
        card_frame(t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.push_id(id_salt, |ui| {
                let view = PrinterSettingsView {
                    settings: &settings,
                    printers: &self.session.printers,
                    custom_media: &[],
                    fixed_paper: Some(&fixed),
                };
                if let Some(action) = printer_settings_section(ui, t, &view) {
                    if action == PrinterSettingsAction::RefreshPrinters {
                        self.session.refresh_printers();
                    } else {
                        let mut s = settings.clone();
                        apply_printer_action(&mut s, action, &self.session.printers);
                        let mut p = paper.clone();
                        p.set_printer_settings(&s);
                        next = Some(p);
                    }
                }

                ui.add_space(6.0);
                let mut p = next.clone().unwrap_or_else(|| paper.clone());
                let mut changed = false;
                egui::Grid::new("paper_color")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .min_col_width(130.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new(tr!("ICC profile:")).color(t.text_dim));
                        ui.horizontal(|ui| {
                            let label = p
                                .icc_profile_path
                                .as_ref()
                                .and_then(|path| path.file_name())
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| tr!("None (Driver)").to_string());
                            if ui
                                .button(truncate_label(&label, 28))
                                .on_hover_text(tr!("Choose ICC profile…"))
                                .clicked()
                                && let Some(path) = rfd::FileDialog::new()
                                    .add_filter("ICC Profile", &["icc", "icm"])
                                    .pick_file()
                            {
                                p.icc_profile_path = Some(path);
                                changed = true;
                            }
                            if p.icc_profile_path.is_some()
                                && ui
                                    .small_button("✕")
                                    .on_hover_text(tr!("No ICC profile: the driver manages colour"))
                                    .clicked()
                            {
                                p.icc_profile_path = None;
                                changed = true;
                            }
                        });
                        ui.end_row();
                        ui.label(RichText::new(tr!("Rendering intent:")).color(t.text_dim));
                        ui.add_enabled_ui(p.icc_profile_path.is_some(), |ui| {
                            egui::ComboBox::from_id_salt("rendering_intent")
                                .selected_text(intent_label(p.rendering_intent))
                                .width(205.0)
                                .show_ui(ui, |ui| {
                                    for intent in RenderingIntent::ALL {
                                        changed |= ui
                                            .selectable_value(
                                                &mut p.rendering_intent,
                                                intent,
                                                intent_label(intent),
                                            )
                                            .changed();
                                    }
                                });
                        });
                        ui.end_row();
                    });
                if changed {
                    next = Some(p);
                }
            });
        });
        next
    }

    fn ui_section_export_and_pdf(&mut self, ui: &mut Ui) {
        let t = self.tokens;

        if ui
            .button(tr!("💾 Export all print sheets as PNG…"))
            .clicked()
            && let Some(dir) = rfd::FileDialog::new().pick_folder()
        {
            self.run_busy(move |app| {
                let _ = app.session.render_all_sheets_to_dir(&dir, 360);
            });
        }

        ui.add_space(6.0);
        card_frame(&t).show(ui, |ui| {
            ui.label(
                RichText::new(tr!("Print-on-Demand PDF Export"))
                    .strong()
                    .color(t.text),
            );
            ui.label(
                RichText::new(tr!("Single-page export in Trim Size + Bleed (Phase 3 — prepared by 3-layer geometry)."))
                .small()
                .color(t.text_dim),
            );
            ui.add_enabled(
                false,
                egui::Button::new(tr!("📄 Export POD PDF… (Phase 3)")),
            );
        });
    }

    fn draw_about_modal(&mut self, ctx: &Context) {
        egui::Window::new(tr!("About LumaZine"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.heading("LumaZine v0.1.0");
                ui.label(tr!(
                    "Fine-Art Photo Zine & Saddle-Stitch Booklet Studio for Linux."
                ));
                ui.label(tr!(
                    "End-to-end 16-bit pipeline (LittleCMS 2, CUPS) — shared with LumaPrint."
                ));
                ui.add_space(8.0);
                if ui.button(tr!("Close")).clicked() {
                    self.show_about_modal = false;
                }
            });
    }
}

/// Scene of a development screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevShotScene {
    /// The first text box of the cover is edited (format bar in the action strip).
    Text,
    /// Like `Text`, with the format bar's *Aa…* panel open.
    TextPanel,
    /// The first image frame of the cover is selected (image actions).
    Image,
    /// Like `Image`, with the settings dock on its *Layout* tab (page layouts).
    Layouts,
    /// The *Layout* tab with the first text style chosen (text styles section).
    Styles,
    /// The *Output* tab (printer settings per paper).
    Output,
    /// A menu of the menu bar open (0 File, 1 View, 2 Edit, 3 Settings, 4 Help).
    Menu(usize),
    /// The *Duplex calibration* dialog open.
    Calibration,
    /// An information and an error notice over the work area.
    Notices,
}

struct DevShot {
    scene: DevShotScene,
    path: PathBuf,
    /// Photo placed into the first image frame of the cover (image scene).
    photo: Option<PathBuf>,
    start: Option<f64>,
    requested: bool,
    /// Steps of the simulated click on a menu title (`Menu` scene).
    menu_click: u8,
}

impl LumaZineApp {
    /// Development aid: shows `scene`, saves the window as a PPM image to `path` and closes.
    /// With `photo`, it is placed into the first image frame of the cover first.
    pub fn screenshot_and_quit(
        &mut self,
        scene: DevShotScene,
        path: PathBuf,
        photo: Option<PathBuf>,
    ) {
        self.dev_shot = Some(DevShot {
            scene,
            path,
            photo,
            start: None,
            requested: false,
            menu_click: 0,
        });
    }

    fn dev_shot_step(&mut self, ctx: &Context) {
        let Some(shot) = self.dev_shot.as_mut() else {
            return;
        };
        let now = ctx.input(|i| i.time);
        let first = shot.start.is_none();
        let start = *shot.start.get_or_insert(now);
        let scene = shot.scene;
        let photo = shot.photo.clone();
        if first
            && let Some(photo) = photo
            && let Ok(asset_id) = self.session.import_photo(&photo)
            && let Some(slot_id) = self
                .session
                .project
                .spreads
                .first()
                .and_then(|s| s.image_slots.first())
                .map(|s| s.id)
        {
            self.run_cmd(ZineCommand::AssignPhoto {
                spread_index: 0,
                slot_id,
                asset_id: Some(asset_id),
            });
        }
        if now - start < 0.5 {
            let cover = self.session.project.spreads.first();
            match scene {
                DevShotScene::Text | DevShotScene::TextPanel => {
                    self.editing_text_slot = cover.and_then(|s| s.text_slots.first()).map(|t| t.id);
                    if scene == DevShotScene::TextPanel {
                        lumaprint_ui_kit::set_more_format_panel_open(ctx, true);
                    }
                }
                DevShotScene::Image | DevShotScene::Layouts => {
                    self.selected_image_slot =
                        cover.and_then(|s| s.image_slots.first()).map(|t| t.id);
                    if scene == DevShotScene::Layouts {
                        self.settings_tab = SettingsTab::Layout;
                    }
                }
                DevShotScene::Output => self.settings_tab = SettingsTab::Output,
                DevShotScene::Calibration => self.show_duplex_calibration = true,
                DevShotScene::Notices => {
                    if self.notices.items().is_empty() {
                        self.notices
                            .info(tr!("Saved {file}", file = "zine.lumazine"));
                        self.notices.error(tr!(
                            "Could not import {file}: {error}",
                            file = "IMG_0042.tif",
                            error = "unsupported TIFF compression"
                        ));
                    }
                }
                DevShotScene::Menu(_) => {}
                DevShotScene::Styles => {
                    self.settings_tab = SettingsTab::Layout;
                    if self.selected_text_style.is_none() {
                        let first = self.session.project.text_styles.first().map(|s| s.id);
                        self.select_text_style(first);
                    }
                }
            }
        }
        let Some(shot) = self.dev_shot.as_mut() else {
            return;
        };
        if now - start > 1.2 && !shot.requested {
            shot.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = image {
            let mut ppm = format!("P6\n{} {}\n255\n", img.width(), img.height()).into_bytes();
            for px in &img.pixels {
                ppm.extend_from_slice(&[px.r(), px.g(), px.b()]);
            }
            if let Err(e) = std::fs::write(&shot.path, ppm) {
                eprintln!("screenshot: {e}");
            }
            // The scene changed the project (photo placed): quit without asking to save.
            self.close_confirmed = true;
            self.pending_discard = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }
}

/// Sets the measured duplex offset of `printer` and `paper_size`, adding an entry if needed.
fn set_duplex_offset(
    offsets: &mut Vec<DuplexOffset>,
    printer: &str,
    paper_size: &str,
    offset_mm: (f64, f64),
) {
    if let Some(entry) = offsets
        .iter_mut()
        .find(|o| o.printer == printer && o.paper_size == paper_size)
    {
        entry.offset_mm = offset_mm;
    } else {
        offsets.push(DuplexOffset {
            printer: printer.to_string(),
            paper_size: paper_size.to_string(),
            offset_mm,
        });
    }
}

impl eframe::App for LumaZineApp {
    /// Development aid: the `Menu` screenshot scene clicks a menu title.
    fn raw_input_hook(&mut self, _ctx: &Context, raw_input: &mut egui::RawInput) {
        let Some(shot) = self.dev_shot.as_mut() else {
            return;
        };
        let DevShotScene::Menu(index) = shot.scene else {
            return;
        };
        let (Some(start), Some(now)) = (shot.start, raw_input.time) else {
            return;
        };
        let Some(rect) = self.menu_title_rects.get(index).filter(|r| r.is_positive()) else {
            return;
        };
        if now - start < 0.5 || shot.menu_click >= 2 {
            return;
        }
        let pos = rect.center();
        raw_input.events.push(egui::Event::PointerMoved(pos));
        raw_input.events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: shot.menu_click == 0,
            modifiers: egui::Modifiers::NONE,
        });
        shot.menu_click += 1;
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.session.duplex_offsets != self.duplex_offsets {
            self.session.duplex_offsets.clone_from(&self.duplex_offsets);
        }
        self.dev_shot_step(ctx);
        // One undo step per gesture (slider drag, frame drag, run of wheel steps).
        self.session
            .set_undo_gesture(lumaprint_ui_kit::edit_gesture(ctx));
        self.render_ui(ctx);
    }

    /// Keeps the dock layout for the next start.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_user_settings();
    }
}

// =============================================================================
// LumaPrint-matched Visual Helpers
// =============================================================================

/// A text box texture with the key of text, format and frame size it shows, and the effective
/// style (with the *fit to frame* size).
struct TextBoxTexture {
    key: u64,
    px_per_mm: f32,
    texture: TextureHandle,
    style: lumaprint_text::TextStyle,
}

/// Hash of everything that changes how a text slot looks in a frame of `size_mm`.
fn text_box_key(slot: &lumazine_doc::TextSlot, size_mm: (f32, f32)) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&slot.text, &slot.font_family, slot.font_size_pt.to_bits()).hash(&mut h);
    (slot.font_weight, slot.italic, slot.font_stretch).hash(&mut h);
    (
        slot.align as u8,
        slot.v_align.factor().to_bits(),
        slot.auto_fit,
    )
        .hash(&mut h);
    (slot.color.r, slot.color.g, slot.color.b).hash(&mut h);
    (
        slot.line_spacing.to_bits(),
        slot.paragraph_spacing.to_bits(),
    )
        .hash(&mut h);
    (size_mm.0.to_bits(), size_mm.1.to_bits()).hash(&mut h);
    h.finish()
}

/// Widget id of the on-canvas editor of a text slot (holds the keyboard focus while editing).
fn text_box_id(slot: SlotId) -> egui::Id {
    egui::Id::new(("lumazine_text_box", slot))
}

/// Preview resolutions: the smallest step that covers the screen resolution of the sheet.
const PREVIEW_DPI_STEPS: [u32; 4] = [150, 225, 300, 400];

/// Preview resolution for a canvas scale of `screen_px_per_mm` physical pixels per millimeter.
fn preview_dpi_for(screen_px_per_mm: f32) -> u32 {
    let needed = screen_px_per_mm * 25.4;
    PREVIEW_DPI_STEPS
        .into_iter()
        .find(|dpi| *dpi as f32 >= needed * 0.9)
        .unwrap_or(PREVIEW_DPI_STEPS[PREVIEW_DPI_STEPS.len() - 1])
}

fn draw_grid_toolbar_button(ui: &mut Ui, tokens: &Tokens, active: bool) -> egui::Response {
    let size = Vec2::new(28.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let (bg, border, fg) = tokens.toggle_colors(active, resp.hovered(), true);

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
            let st = Stroke::new(0.6_f32, GRID_GUIDE_COLOR.gamma_multiply(0.7));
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
            let st = Stroke::new(0.7_f32, GRID_GUIDE_COLOR);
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
                                st,
                                4.0,
                                3.0,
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
                                st,
                                4.0,
                                3.0,
                            );
                            prev_y = Some(y);
                        }
                    }
                }
            }
        }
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
        text_styles: lumazine_doc::default_text_styles(),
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

/// Format of the kit's format bar from a text box format.
fn kit_format(f: &TextSlotFormat) -> TextFormat {
    TextFormat {
        family: f.font_family.clone(),
        weight: f.font_weight,
        italic: f.italic,
        stretch: f.font_stretch,
        size_pt: f.font_size_pt,
        horizontal: match f.align {
            TextAlign::Left => AxisAlign::Start,
            TextAlign::Center => AxisAlign::Center,
            TextAlign::Right => AxisAlign::End,
        },
        vertical: f.v_align,
        auto_fit: f.auto_fit,
        color: [f.color.r, f.color.g, f.color.b],
        line_spacing: f.line_spacing,
        paragraph_spacing: f.paragraph_spacing,
    }
}

/// Text box format from the kit's format bar.
fn doc_format(f: &TextFormat) -> TextSlotFormat {
    TextSlotFormat {
        font_family: f.family.clone(),
        font_weight: f.weight,
        italic: f.italic,
        font_stretch: f.stretch,
        font_size_pt: f.size_pt,
        align: match f.horizontal {
            AxisAlign::Start => TextAlign::Left,
            AxisAlign::Center => TextAlign::Center,
            AxisAlign::End => TextAlign::Right,
        },
        v_align: f.vertical,
        auto_fit: f.auto_fit,
        color: lumaprint_color::Rgb8::new(f.color[0], f.color[1], f.color[2]),
        line_spacing: f.line_spacing,
        paragraph_spacing: f.paragraph_spacing,
    }
}

/// Shown name of a style: the built-in styles in the UI language until renamed.
fn style_label(style: &TextFormatStyle) -> String {
    match style.name.as_str() {
        "Body text" => tr!("Body text").to_string(),
        "Title" => tr!("Title").to_string(),
        "Subtitle" => tr!("Subtitle").to_string(),
        "Caption" => tr!("Caption").to_string(),
        "Colophon" => tr!("Colophon").to_string(),
        name => name.to_string(),
    }
}

/// *Style 1*, *Style 2* … – the first number no style uses.
fn new_style_name(styles: &[TextFormatStyle]) -> String {
    (1..)
        .map(|n| tr!("Style {n}", n = n))
        .find(|name| !styles.iter().any(|s| style_label(s) == *name))
        .unwrap_or_default()
}

/// Computes the move-handle pill rect placed cleanly clear of the top-center `N` resize handle.
fn move_handle_rect(r_scr: Rect, canvas_rect: Rect) -> Rect {
    let y = if r_scr.top() - canvas_rect.top() >= 28.0 {
        r_scr.top() - 21.0
    } else {
        (r_scr.top() + 21.0).min(r_scr.center().y)
    };
    Rect::from_center_size(Pos2::new(r_scr.center().x, y), Vec2::new(30.0, 22.0))
}

/// Move grip above a selected frame, styled like the resize handles: a pill with a painted
/// four-way arrow in its center, enlarged and inverted on hover.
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
    paint_move_arrows(p, draw_r.center(), 7.0, rim);
}

/// Four-way arrow (move symbol) of half size `r` around `c`.
fn paint_move_arrows(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    p.line_segment([c - Vec2::new(r, 0.0), c + Vec2::new(r, 0.0)], stroke);
    p.line_segment([c - Vec2::new(0.0, r), c + Vec2::new(0.0, r)], stroke);
    let head = 3.2;
    for dir in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
        let tip = c + dir * (r + 0.8);
        let side = Vec2::new(-dir.y, dir.x) * head;
        let base = tip - dir * head;
        p.add(egui::Shape::convex_polygon(
            vec![tip, base + side, base - side],
            color,
            Stroke::NONE,
        ));
    }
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

/// One row of the text style list: the full width, name left, number of text boxes right.
fn style_list_row(
    ui: &mut Ui,
    t: &Tokens,
    name: &str,
    uses: usize,
    selected: bool,
) -> egui::Response {
    let height = ui.spacing().interact_size.y.max(24.0);
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let resp = resp.on_hover_text(format!("{}: {uses}", tr!("Text boxes with this style")));
    let hovered = resp.hovered();
    let (fill, ink) = if selected {
        (t.accent, t.accent_text)
    } else if hovered {
        (t.hover, t.text)
    } else {
        (Color32::TRANSPARENT, t.text)
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(t.radius), fill);
    let font = egui::TextStyle::Body.resolve(ui.style());
    p.text(
        Pos2::new(rect.left() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        font.clone(),
        ink,
    );
    p.text(
        Pos2::new(rect.right() - 8.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        uses.to_string(),
        font,
        if selected { ink } else { t.text_dim },
    );
    resp
}

/// Applies a change of the printer settings section to `settings` like LumaPrint (driver
/// defaults of a new queue, media with its paper feed, media constraints), without LumaPrint's
/// colour management and custom media.
fn apply_printer_action(
    settings: &mut PrinterSettings,
    action: PrinterSettingsAction,
    printers: &[lumaprint_cups::SystemPrinter],
) {
    let printer = |queue: &str| printers.iter().find(|p| p.queue_name == queue);
    match action {
        PrinterSettingsAction::SelectQueue(queue) => {
            if let Some(sp) = printer(&queue) {
                let caps = &sp.capabilities;
                settings.select_queue(
                    queue,
                    caps.default_page_size(),
                    caps.default_media_type(),
                    caps.default_input_slot(),
                    caps.default_resolution(),
                );
            } else {
                settings.printer_queue = queue;
            }
        }
        PrinterSettingsAction::SetMediaKey(key) => {
            if let Some(media) = lumaprint_doc::find_media_type(&key) {
                settings.set_builtin_media(media);
            } else {
                settings.media_key = key;
            }
        }
        PrinterSettingsAction::SetPaperSizeKey(key) => settings.paper_size_key = key,
        PrinterSettingsAction::SetInputSlotKey(slot) => settings.set_input_slot_key(slot),
        PrinterSettingsAction::SetPaperSource { source, borderless } => {
            settings.set_paper_source(source, borderless);
        }
        PrinterSettingsAction::SetResolutionKey(res) => settings.resolution_key = res,
        PrinterSettingsAction::SetPrintQuality(q) => settings.set_print_quality(q),
        PrinterSettingsAction::SetDetailed(d) => settings.detailed = d,
        PrinterSettingsAction::RefreshPrinters => {}
    }
    let fallback = printer(&settings.printer_queue)
        .and_then(|sp| {
            let caps = &sp.capabilities;
            caps.resolutions
                .iter()
                .find(|r| r.code.eq_ignore_ascii_case("Max"))
                .map(|r| r.code.clone())
                .or_else(|| Some(caps.default_resolution()))
        })
        .unwrap_or_else(|| String::from("Max"));
    let media = settings.media_key.clone();
    settings.apply_media_constraints(&media, || fallback);
}

fn intent_label(intent: RenderingIntent) -> &'static str {
    match intent {
        RenderingIntent::Perceptual => tr!("Perceptual"),
        RenderingIntent::RelativeColorimetric => tr!("Relative colorimetric"),
        RenderingIntent::Saturation => tr!("Saturation"),
        RenderingIntent::AbsoluteColorimetric => tr!("Absolute colorimetric"),
    }
}
/// Display name of a built-in layout.
fn layout_name(template: BuiltinTemplate) -> &'static str {
    match template {
        BuiltinTemplate::CoverClassicTitle => tr!("Cover: photo with title below"),
        BuiltinTemplate::CoverFullBleed => tr!("Cover: full-bleed photo with title"),
        BuiltinTemplate::SingleClassic => tr!("One photo with margin"),
        BuiltinTemplate::SingleFullBleed => tr!("One photo, full bleed"),
        BuiltinTemplate::SingleWithCaption => tr!("One photo with caption"),
        BuiltinTemplate::TwoUpVertical => tr!("Two photos, stacked"),
        BuiltinTemplate::TwoUpHorizontal => tr!("Two photos, side by side"),
        BuiltinTemplate::EditorialAsymmetric => tr!("Two photos, large and small"),
        BuiltinTemplate::CenterSpread => tr!("Spread photo within the margins"),
        BuiltinTemplate::CenterSpreadPanorama => tr!("Panorama across the spread, full bleed"),
        BuiltinTemplate::ColophonPage => tr!("Colophon text"),
        BuiltinTemplate::BlankPage => tr!("Blank page"),
    }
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
            ui_theme: Some(ThemeKind::BreezeDark.settings_key()),
            ui_scale: 1.1,
            lang: Some("de".to_string()),
            pool_position: FilmstripPosition::RightTabbed,
            page_list_position: PageListPosition::Left,
            left_dock_collapsed: true,
            bottom_dock_collapsed: false,
            right_dock_collapsed: false,
            screen_pixels_per_mm: Some(5.45),
            recent_fonts: vec!["Noto Serif".to_string()],
            recent_projects: vec![PathBuf::from("/z/a.lumazine")],
            duplex_offsets: vec![DuplexOffset {
                printer: "P900".to_string(),
                paper_size: "A4".to_string(),
                offset_mm: (0.4, -1.2),
            }],
        };
        let json = serde_json::to_string(&s).expect("serialize settings");
        let back: UserSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert_eq!(back, s);
        let dock = back.dock_layout();
        assert_eq!(dock.pool, FilmstripPosition::RightTabbed);
        assert_eq!(dock.page_list, PageListPosition::Left);
        assert!(dock.left_collapsed && dock.right_shows_pool());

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

        // Frame 3: Ctrl+Wheel zooms the canvas without scaling egui `ctx.zoom_factor()`
        let mut wheel_raw = raw;
        wheel_raw.modifiers = egui::Modifiers::CTRL;
        wheel_raw.events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, 1.0),
            modifiers: egui::Modifiers::CTRL,
        });
        let center = app.last_canvas_area.center();
        wheel_raw
            .events
            .insert(0, egui::Event::PointerMoved(center));
        let _ = ctx.run(wheel_raw, |ctx| app.render_ui(ctx));
        assert!(
            app.view.relative_to_fit() > 1.01,
            "Ctrl+Wheel should zoom canvas"
        );
        assert!(
            (ctx.zoom_factor() - 1.0).abs() < 1e-4,
            "GUI zoom must stay 1.0"
        );
    }

    #[test]
    fn photos_swap_between_sheet_list_thumbnails() {
        let mut app = LumaZineApp::new();
        let ctx = Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1520.0, 960.0))),
            ..Default::default()
        };
        let _ = ctx.run(input.clone(), |ctx| app.render_ui(ctx));
        let _ = ctx.run(input, |ctx| app.render_ui(ctx));
        let rects = app.last_card_slot_rects.clone();
        let (a_spread, a_slot, _, _) = *rects
            .iter()
            .find(|(s, ..)| *s == 0)
            .expect("cover thumbnail has a frame");
        let &(b_spread, b_slot, b_rect, _) = rects
            .iter()
            .find(|(s, ..)| *s == 1)
            .expect("spread 1 thumbnail has a frame");
        let set = |app: &mut LumaZineApp, spread: usize, slot, asset| {
            app.session.project.spreads[spread]
                .find_image_slot_mut(slot)
                .expect("slot")
                .asset_id = Some(AssetId(asset));
        };
        set(&mut app, a_spread, a_slot, 1);
        set(&mut app, b_spread, b_slot, 2);

        app.drop_drag(
            DragPayload::SlotImage {
                spread_index: a_spread,
                slot_id: a_slot,
                asset_id: AssetId(1),
            },
            b_rect.center(),
        );
        let asset = |app: &LumaZineApp, spread: usize, slot| {
            app.session.project.spreads[spread]
                .find_image_slot(slot)
                .and_then(|s| s.asset_id)
        };
        assert_eq!(asset(&app, a_spread, a_slot), Some(AssetId(2)));
        assert_eq!(asset(&app, b_spread, b_slot), Some(AssetId(1)));

        // A pool photo dropped on a thumbnail frame goes into exactly that frame.
        app.drop_drag(DragPayload::PoolImage(AssetId(3)), b_rect.center());
        assert_eq!(asset(&app, b_spread, b_slot), Some(AssetId(3)));
    }

    #[test]
    fn text_box_is_edited_on_the_page() {
        let mut app = LumaZineApp::new();
        let ctx = Context::default();
        let frame = |time: f64, events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1520.0, 960.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let title = |app: &LumaZineApp| app.session.project.spreads[0].text_slots[0].text.clone();
        let key = |key: Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };

        let _ = ctx.run(frame(0.0, vec![]), |ctx| app.render_ui(ctx));
        app.editing_text_slot = app.session.project.spreads[0]
            .text_slots
            .first()
            .map(|t| t.id);
        let before = title(&app);
        let _ = ctx.run(frame(0.1, vec![]), |ctx| app.render_ui(ctx));
        assert!(
            ctx.wants_keyboard_input(),
            "the text box holds the keyboard focus"
        );

        // Typing appends at the caret (end of the text), Backspace deletes, Enter breaks.
        let typed = vec![
            egui::Event::Text("!x".into()),
            key(Key::Backspace),
            key(Key::Enter),
            egui::Event::Text("Ö".into()),
        ];
        let _ = ctx.run(frame(0.2, typed), |ctx| {
            app.session
                .set_undo_gesture(lumaprint_ui_kit::edit_gesture(ctx));
            app.render_ui(ctx);
        });
        assert_eq!(title(&app), format!("{before}!\nÖ"));

        // Home + Shift+End selects the line, typing replaces it.
        let select = vec![
            key(Key::Home),
            egui::Event::Key {
                key: Key::End,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            },
            egui::Event::Text("Zwei".into()),
        ];
        let _ = ctx.run(frame(0.4, select), |ctx| {
            app.session
                .set_undo_gesture(lumaprint_ui_kit::edit_gesture(ctx));
            app.render_ui(ctx);
        });
        assert_eq!(title(&app), format!("{before}!\nZwei"));

        // The typing run is a single undo step.
        assert!(app.session.undo());
        assert_eq!(title(&app), before);

        // Escape ends editing and gives the keyboard back to the app.
        let _ = ctx.run(frame(2.0, vec![key(Key::Escape)]), |ctx| app.render_ui(ctx));
        let _ = ctx.run(frame(2.1, vec![]), |ctx| app.render_ui(ctx));
        assert_eq!(app.editing_text_slot, None);
        assert!(!ctx.wants_keyboard_input());
    }

    #[test]
    fn closing_with_unsaved_changes_asks_first() {
        let mut app = LumaZineApp::new();
        let ctx = Context::default();
        let frame = |close: bool| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1520.0, 960.0))),
                ..Default::default()
            };
            if close {
                input.viewports.insert(
                    egui::ViewportId::ROOT,
                    egui::ViewportInfo {
                        events: vec![egui::ViewportEvent::Close],
                        ..Default::default()
                    },
                );
            }
            input
        };
        let cancelled = |out: &egui::FullOutput| {
            out.viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_some_and(|v| v.commands.contains(&egui::ViewportCommand::CancelClose))
        };
        for _ in 0..3 {
            let _ = ctx.run(frame(false), |ctx| app.render_ui(ctx));
        }
        assert!(!app.is_modified(), "a new zine has nothing to save");
        let out = ctx.run(frame(true), |ctx| app.render_ui(ctx));
        assert!(!cancelled(&out), "closes without asking");

        // A change: closing is held back and asks.
        app.session.project.title = String::from("Changed");
        let out = ctx.run(frame(true), |ctx| app.render_ui(ctx));
        assert!(cancelled(&out));
        assert_eq!(app.pending_discard, Some(DiscardAction::Quit));

        // *Don't save* lets it close.
        app.pending_discard = None;
        app.perform(DiscardAction::Quit);
        let out = ctx.run(frame(true), |ctx| app.render_ui(ctx));
        assert!(!cancelled(&out));

        // New / open ask as well; undoing the change back needs no question.
        let mut app = LumaZineApp::new();
        app.run_cmd(ZineCommand::AddImageSlot {
            spread_index: 0,
            grid: GridRect::new(1, 9, 2, 2),
        });
        app.request(DiscardAction::New);
        assert_eq!(app.pending_discard, Some(DiscardAction::New));
        app.pending_discard = None;
        assert!(app.session.undo());
        assert!(!app.is_modified());
    }

    #[test]
    fn slow_work_runs_once_the_wait_cursor_shows() {
        let mut app = LumaZineApp::new();
        let ctx = Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1520.0, 960.0))),
            ..Default::default()
        };
        app.run_busy(|app| app.notices.info("done"));
        let mut cursors = Vec::new();
        for _ in 0..2 {
            let out = ctx.run(input(), |ctx| app.render_ui(ctx));
            cursors.push(out.platform_output.cursor_icon);
            assert!(
                app.notices.items().is_empty(),
                "not before the cursor showed"
            );
        }
        assert!(cursors.iter().all(|c| *c == egui::CursorIcon::Wait));
        let _ = ctx.run(input(), |ctx| app.render_ui(ctx));
        assert_eq!(app.notices.items()[0].text, "done");
        assert!(app.busy.is_none());
    }

    #[test]
    fn a_measured_duplex_offset_replaces_the_one_of_the_same_printer_and_size() {
        let mut offsets = Vec::new();
        set_duplex_offset(&mut offsets, "P900", "A4", (1.0, 0.0));
        set_duplex_offset(&mut offsets, "P900", "A3", (0.0, 2.0));
        set_duplex_offset(&mut offsets, "P900", "A4", (0.4, -0.3));
        assert_eq!(offsets.len(), 2);
        assert_eq!(offsets[0].offset_mm, (0.4, -0.3));
        assert_eq!(offsets[1].paper_size, "A3");
    }

    #[test]
    fn recent_projects_are_newest_first_without_duplicates() {
        let mut recent = Vec::new();
        for i in 0..12 {
            remember_project(&mut recent, Path::new(&format!("/z/{i}.lumazine")));
        }
        remember_project(&mut recent, Path::new("/z/5.lumazine"));
        assert_eq!(recent.len(), RECENT_PROJECTS_MAX);
        assert_eq!(recent[0], Path::new("/z/5.lumazine"));
        assert_eq!(recent[1], Path::new("/z/11.lumazine"));
        assert_eq!(
            recent.iter().filter(|p| p.ends_with("5.lumazine")).count(),
            1
        );
    }

    #[test]
    fn selecting_text_with_the_mouse_does_not_draw_a_new_frame() {
        let mut app = LumaZineApp::new();
        let ctx = Context::default();
        let frame = |time: f64, events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1520.0, 960.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        // A text frame where an image frame was: its screen rect is the image frame's.
        let spread = app.active_spread;
        app.session.project.spreads[spread].text_slots.clear();
        app.run_cmd(ZineCommand::AddImageSlot {
            spread_index: spread,
            grid: GridRect::new(1, 9, 3, 2),
        });
        let id = app.session.project.spreads[spread]
            .image_slots
            .last()
            .map(|s| s.id)
            .expect("new frame");
        let _ = ctx.run(frame(0.0, vec![]), |ctx| app.render_ui(ctx));
        let rect = app
            .last_canvas_slot_rects
            .iter()
            .find(|(sid, _)| *sid == id)
            .map(|(_, r)| *r)
            .expect("frame on screen");
        app.turn_into_text_frame(id, String::from("Some words to select"));
        let frames_before = app.session.project.spreads[spread].image_slots.len();
        let _ = ctx.run(frame(0.1, vec![]), |ctx| app.render_ui(ctx));

        // Press inside the text, drag to its right end, release.
        // Away from the edges (resize handles) and the move grip.
        let from = rect.lerp_inside(Vec2::new(0.2, 0.6));
        let to = rect.lerp_inside(Vec2::new(0.8, 0.6));
        let step = |app: &mut LumaZineApp, time: f64, events: Vec<egui::Event>| {
            let _ = ctx.run(frame(time, events), |ctx| app.render_ui(ctx));
        };
        step(
            &mut app,
            0.2,
            vec![egui::Event::PointerMoved(from), button(from, true)],
        );
        for i in 1..=6 {
            let p = from + (to - from) * (i as f32 / 6.0);
            step(
                &mut app,
                0.2 + f64::from(i) * 0.05,
                vec![egui::Event::PointerMoved(p)],
            );
            assert!(
                app.grid_drag.is_none(),
                "no frame is drawn while selecting text: {:?}",
                app.grid_drag
            );
        }
        step(&mut app, 0.6, vec![button(to, false)]);
        step(&mut app, 0.7, vec![]);
        assert_eq!(
            app.session.project.spreads[spread].image_slots.len(),
            frames_before,
            "no new frame"
        );
        assert_eq!(app.editing_text_slot, Some(id));
    }

    #[test]
    fn empty_frames_become_text_frames_or_are_deleted() {
        let mut app = LumaZineApp::new();
        let ctx = Context::default();
        let frame = |time: f64, events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1520.0, 960.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let key = |key: Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let new_empty_frame = |app: &mut LumaZineApp| {
            let spread = app.active_spread;
            app.run_cmd(ZineCommand::AddImageSlot {
                spread_index: spread,
                grid: GridRect::new(1, 9, 2, 2),
            });
            app.session.project.spreads[spread]
                .image_slots
                .last()
                .map(|s| s.id)
                .expect("new frame")
        };
        let _ = ctx.run(frame(0.0, vec![]), |ctx| app.render_ui(ctx));

        // Typing into a selected empty frame turns it into a text frame and keeps editing.
        let id = new_empty_frame(&mut app);
        app.selected_image_slot = Some(id);
        let _ = ctx.run(frame(0.1, vec![egui::Event::Text("Hi".into())]), |ctx| {
            app.render_ui(ctx);
        });
        let spread = &app.session.project.spreads[app.active_spread];
        assert!(spread.find_image_slot(id).is_none());
        assert_eq!(
            spread.find_text_slot(id).map(|t| t.text.as_str()),
            Some("Hi")
        );
        assert_eq!(app.editing_text_slot, Some(id));
        let _ = ctx.run(frame(0.2, vec![]), |ctx| app.render_ui(ctx));
        let _ = ctx.run(frame(0.3, vec![egui::Event::Text("!".into())]), |ctx| {
            app.render_ui(ctx);
        });
        let text = |app: &LumaZineApp| {
            app.session.project.spreads[app.active_spread]
                .find_text_slot(id)
                .map(|t| t.text.clone())
        };
        assert_eq!(text(&app).as_deref(), Some("Hi!"));
        let _ = ctx.run(frame(0.4, vec![key(Key::Escape)]), |ctx| app.render_ui(ctx));
        let _ = ctx.run(frame(0.5, vec![]), |ctx| app.render_ui(ctx));
        assert_eq!(app.editing_text_slot, None);

        // Delete removes an empty frame.
        let id = new_empty_frame(&mut app);
        app.selected_image_slot = Some(id);
        let _ = ctx.run(frame(1.0, vec![key(Key::Delete)]), |ctx| app.render_ui(ctx));
        let spread = &app.session.project.spreads[app.active_spread];
        assert!(spread.find_image_slot(id).is_none());
        assert_eq!(app.selected_image_slot, None);

        // A double click into an empty frame starts a text frame (text frames above it would
        // take the click, so the spread has none here).
        let spread = app.active_spread;
        app.session.project.spreads[spread].text_slots.clear();
        let id = new_empty_frame(&mut app);
        let _ = ctx.run(frame(2.0, vec![]), |ctx| app.render_ui(ctx));
        let Some(pos) = app
            .last_canvas_slot_rects
            .iter()
            .find(|(sid, _)| *sid == id)
            .map(|(_, r)| r.center())
        else {
            panic!("frame on the canvas");
        };
        let click = |pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut t = 2.1;
        for _ in 0..2 {
            let _ = ctx.run(
                frame(t, vec![egui::Event::PointerMoved(pos), click(true)]),
                |ctx| app.render_ui(ctx),
            );
            let _ = ctx.run(frame(t + 0.05, vec![click(false)]), |ctx| {
                app.render_ui(ctx);
            });
            t += 0.1;
        }
        let spread = &app.session.project.spreads[app.active_spread];
        assert!(
            spread.find_text_slot(id).is_some(),
            "double click made a text frame"
        );
        assert_eq!(app.editing_text_slot, Some(id));
    }

    #[test]
    fn text_styles_show_in_dock_and_strip() {
        let mut app = LumaZineApp::new();
        let ctx = Context::default();
        let frame = |time: f64| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1520.0, 960.0))),
            time: Some(time),
            ..Default::default()
        };
        app.settings_tab = SettingsTab::Layout;
        let Some(slot) = app.session.project.spreads[0].text_slots.first().cloned() else {
            panic!("cover has text");
        };
        let style = slot.style.expect("template text has a style");
        app.select_text_style(Some(style));
        app.editing_text_slot = Some(slot.id);
        for i in 0..3 {
            let _ = ctx.run(frame(f64::from(i) * 0.1), |ctx| app.render_ui(ctx));
        }
        assert_eq!(app.selected_text_style, Some(style));
        assert!(!app.text_style_name.is_empty());

        // Editing the style in the dock reaches the box.
        let mut format = app
            .session
            .project
            .text_style(style)
            .map(|s| s.format.clone())
            .expect("format");
        format.font_size_pt += 3.0;
        let size = format.font_size_pt;
        app.run_cmd(ZineCommand::UpdateTextStyle { style, format });
        let _ = ctx.run(frame(1.0), |ctx| app.render_ui(ctx));
        let slot = app.session.project.spreads[0]
            .find_text_slot(slot.id)
            .cloned()
            .expect("slot");
        assert_eq!(slot.font_size_pt, size);
    }
}

#[cfg(test)]
mod app_icon_tests {
    #[test]
    fn the_window_icon_decodes_at_128_pixels() {
        let icon = super::app_icon_data();
        assert_eq!((icon.width, icon.height), (128, 128));
        assert_eq!(icon.rgba.len(), 128 * 128 * 4);
    }
}
