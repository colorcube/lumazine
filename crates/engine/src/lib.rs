//! L5 Session State, Command Registry (Undo/Redo), and CUPS Print-Pass Orchestration (`lumazine-engine`).
//!
//! Every user-visible mutation to `ZineProject` flows through `ZineSession::execute(ZineCommand)`,
//! guaranteeing identical behavior between `lumazine-cli`, the desktop GUI, and automated tests.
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

use lumaprint_cms::{CmsError, IccProfile};
use lumaprint_codecs::{CodecError, load_image_file, save_png8_with_dpi};
use lumaprint_cups::{
    CupsError, CupsSpoolRequest, DriverColorControl, SystemPrinter, bordered_spool_crop,
    build_lp_command_args, discover_system_printers, set_sheet_raster_options, submit_cups_job,
    verify_printer_reachable,
};
use lumaprint_geom::FrameAlign;
use lumaprint_i18n::tr;
use lumazine_doc::{
    AssetId, BODY_TEXT_STYLE, DocError, GridRect, GutterRule, ImageFit, ImageSlot, MarkMode,
    PageMarginsMm, PaperProfile, SlotId, TextSlot, TextSlotFormat, TextSlotRole, TextStyleId,
    ZineGeometry, ZineProject,
};
use lumazine_doc::{DuplexFlip, DuplexOffset};
use lumazine_grid::{
    BuiltinTemplate, GridError, PageSide, apply_page_template, apply_spread_template,
    is_gutter_crossing_allowed, move_vertical_divider, resize_image_slot_on_grid,
    resize_text_slot_on_grid, validate_grid_rect,
};
use lumazine_impose::{
    ImposeError, PrintPassKind, SheetSide, back_side_placement, build_print_passes,
    impose_saddle_stitch, solve_sheet_side,
};
use lumazine_render::{
    CalibrationSide, CalibrationText, LoadedImageMap, RenderError,
    render_duplex_calibration_sheet_16bit, render_sheet_side_16bit, render_spread_16bit,
    render_spread_16bit_with_options, rotate_buffer_90_cw,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Maximum undo history depth (same as LumaPrint).
pub const MAX_UNDO_HISTORY: usize = 50;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("document error: {0}")]
    Doc(#[from] DocError),
    #[error("grid error: {0}")]
    Grid(#[from] GridError),
    #[error("imposition error: {0}")]
    Impose(#[from] ImposeError),
    #[error("render error: {0}")]
    Render(#[from] RenderError),
    #[error("codec error: {0}")]
    Codec(#[from] CodecError),
    #[error("CMS error: {0}")]
    Cms(#[from] CmsError),
    #[error("CUPS error: {0}")]
    Cups(#[from] CupsError),
    #[error("slot {slot_id:?} not found on spread {spread_index}")]
    SlotNotFound {
        spread_index: usize,
        slot_id: SlotId,
    },
    #[error("text style {0:?} not found")]
    TextStyleNotFound(TextStyleId),
    #[error("print pass {0:?} is not present in this zine")]
    PrintPassNotAvailable(PrintPassKind),
    #[error("no CUPS printer queue configured for this paper profile")]
    NoPrinterConfigured,
    #[error("I/O error: {0}")]
    Io(String),
}

/// All document-mutating actions supported by `ZineSession`.
#[derive(Debug, Clone)]
pub enum ZineCommand {
    SetTitle(String),
    SetGeometry(ZineGeometry),
    AddPages4,
    RemovePages4,
    /// Moves inner spread `from` to position `to` (the cover stays first).
    MoveSpread {
        from: usize,
        to: usize,
    },
    SetGutterRule(GutterRule),
    SetDefaultMargins(PageMarginsMm),
    ApplyPageTemplate {
        spread_index: usize,
        side: PageSide,
        template: BuiltinTemplate,
    },
    ApplySpreadTemplate {
        spread_index: usize,
        template: BuiltinTemplate,
    },
    ResizeImageSlot {
        spread_index: usize,
        slot_id: SlotId,
        new_grid: GridRect,
    },
    MoveVerticalDivider {
        spread_index: usize,
        old_col: u8,
        new_col: u8,
    },
    AssignPhoto {
        spread_index: usize,
        slot_id: SlotId,
        asset_id: Option<AssetId>,
    },
    /// 1-click photo swap between any two slots anywhere in the zine, preserving each slot's grid & fit.
    SwapSlotPhotos {
        a_spread: usize,
        a_slot: SlotId,
        b_spread: usize,
        b_slot: SlotId,
    },
    /// All placed photos of the zine: fit or fill their frame (zoom and position reset; rotation
    /// and mirroring stay).
    SetAllPhotosFit(ImageFit),
    /// Takes all photos out of their frames (they stay in the pool, the frames stay empty).
    RemoveAllPhotosFromFrames,
    UpdateSlotCrop {
        spread_index: usize,
        slot_id: SlotId,
        fit: ImageFit,
        pan_x: f32,
        pan_y: f32,
        zoom: f32,
        rotation_quarter_turns: u8,
        flip_horizontal: bool,
        flip_vertical: bool,
    },
    /// Position of a fitted photo that does not fill its slot.
    SetSlotAlign {
        spread_index: usize,
        slot_id: SlotId,
        align: FrameAlign,
    },
    UpdateTextSlot {
        spread_index: usize,
        slot_id: SlotId,
        text: String,
        visible: bool,
    },
    /// Font, size, alignment, *fit to frame* and color of a text slot.
    SetTextSlotFormat {
        spread_index: usize,
        slot_id: SlotId,
        format: TextSlotFormat,
    },
    /// Gives a text box the format style `style` and its format (also: back to the style).
    SetTextSlotStyle {
        spread_index: usize,
        slot_id: SlotId,
        style: TextStyleId,
    },
    /// Changes a format style; its text boxes follow except where they deviate.
    UpdateTextStyle {
        style: TextStyleId,
        format: TextSlotFormat,
    },
    /// Adds a format style, optionally assigned to a text box (`(spread_index, slot_id)`).
    AddTextStyle {
        name: String,
        format: TextSlotFormat,
        assign_to: Option<(usize, SlotId)>,
    },
    RenameTextStyle {
        style: TextStyleId,
        name: String,
    },
    /// Removes a format style (not the last); its boxes keep their look.
    RemoveTextStyle(TextStyleId),
    SetCoverPaper(Option<PaperProfile>),
    SetInnerPaper(PaperProfile),
    SetDuplexOffset {
        dx_mm: f64,
        dy_mm: f64,
    },
    SetMarkMode(MarkMode),
    /// Automatically distributes pool images onto free slots across spreads (matching LumaPrint).
    AutoDistributePoolImages {
        only_unassigned: bool,
    },
    /// Removes a photo from the photo pool and clears any slots referencing it.
    RemovePhotoFromPool(AssetId),
    /// Adds a new empty image slot snapped to `grid`.
    AddImageSlot {
        spread_index: usize,
        grid: GridRect,
    },
    /// Adds a new minimalist text slot snapped to `grid`.
    AddTextSlot {
        spread_index: usize,
        role: TextSlotRole,
        grid: GridRect,
        text: String,
    },
    /// Resizes or moves an existing text slot on the parametric grid.
    ResizeTextSlot {
        spread_index: usize,
        slot_id: SlotId,
        new_grid: GridRect,
    },
    /// Removes an image or text slot from `spread_index`.
    RemoveSlot {
        spread_index: usize,
        slot_id: SlotId,
    },
    /// Turns an empty image frame into a text frame with `text` (same id and place). A frame
    /// that holds a photo is left alone.
    ConvertImageSlotToText {
        spread_index: usize,
        slot_id: SlotId,
        text: String,
    },
    /// Turns an empty text frame into an empty image frame (same id and place).
    ConvertTextSlotToImage {
        spread_index: usize,
        slot_id: SlotId,
    },
}

/// The project a new zine starts with: 12 pages, cover and colophon on the first spread, one
/// photo per page on the others; empty frames show their photos with `default_fit`.
#[must_use]
pub fn starter_project(default_fit: ImageFit) -> ZineProject {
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
    let _ = apply_page_template(
        &mut proj,
        0,
        PageSide::Right,
        BuiltinTemplate::CoverClassicTitle,
    );
    let _ = apply_page_template(&mut proj, 0, PageSide::Left, BuiltinTemplate::ColophonPage);
    for idx in 1..proj.spreads.len() {
        let _ = apply_page_template(
            &mut proj,
            idx,
            PageSide::Left,
            BuiltinTemplate::SingleClassic,
        );
        let _ = apply_page_template(
            &mut proj,
            idx,
            PageSide::Right,
            BuiltinTemplate::SingleClassic,
        );
    }
    proj.default_image_fit = default_fit;
    for spread in &mut proj.spreads {
        for slot in &mut spread.image_slots {
            if slot.asset_id.is_none() {
                slot.fit = default_fit;
            }
        }
    }
    proj
}

/// Active editing & printing session for a LumaZine project.
pub struct ZineSession {
    pub project: ZineProject,
    pub loaded_images: LoadedImageMap,
    pub printers: Vec<SystemPrinter>,
    /// Measured duplex offsets per printer and paper size (from the app settings).
    pub duplex_offsets: Vec<DuplexOffset>,
    undo_stack: Vec<ZineProject>,
    redo_stack: Vec<ZineProject>,
    /// The edit gesture in progress (see [`ZineSession::set_undo_gesture`]).
    undo_gesture: Option<u64>,
    /// The current gesture already recorded its undo snapshot.
    undo_group_recorded: bool,
}

impl ZineSession {
    /// Creates a new session around `project`.
    pub fn new(mut project: ZineProject) -> Self {
        project.link_text_styles(true);
        Self {
            project,
            loaded_images: LoadedImageMap::new(),
            printers: Vec::new(),
            duplex_offsets: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            undo_gesture: None,
            undo_group_recorded: false,
        }
    }

    /// Loads a `.lumazine` project from disk and attempts to decode all referenced pool images.
    pub fn open_file(path: impl AsRef<Path>) -> Result<Self, EngineError> {
        let project = ZineProject::load_from_file(path)?;
        let mut session = Self::new(project);
        session.reload_pool_images();
        Ok(session)
    }

    /// Saves the current project to disk.
    pub fn save_file(&self, path: impl AsRef<Path>) -> Result<(), EngineError> {
        self.project.save_to_file(path)?;
        Ok(())
    }

    /// Discovers installed CUPS printers on the system via `lumaprint-cups`.
    pub fn refresh_printers(&mut self) {
        self.printers = discover_system_printers();
        self.adopt_default_printer();
    }

    /// Papers without a known printer queue take the default printer (else the first) with its
    /// driver defaults, as LumaPrint does; without printers nothing changes. Not an undo step.
    pub fn adopt_default_printer(&mut self) {
        let Some(sp) = self
            .printers
            .iter()
            .find(|p| p.is_default)
            .or_else(|| self.printers.first())
            .cloned()
        else {
            return;
        };
        let printers = &self.printers;
        let setup = &mut self.project.print_setup;
        for paper in std::iter::once(&mut setup.inner_paper).chain(setup.cover_paper.as_mut()) {
            if printers.iter().any(|p| p.queue_name == paper.queue_name) {
                continue;
            }
            let mut settings = paper.printer_settings();
            let caps = &sp.capabilities;
            settings.select_queue(
                sp.queue_name.clone(),
                caps.default_page_size(),
                caps.default_media_type(),
                caps.default_input_slot(),
                caps.default_resolution(),
            );
            paper.set_printer_settings(&settings);
        }
    }

    /// Imports an image file into the project's photo pool (decoding 16-bit pixels + embedded ICC).
    pub fn import_photo(&mut self, path: impl AsRef<Path>) -> Result<AssetId, EngineError> {
        let p = path.as_ref();
        let loaded = load_image_file(p)?;
        self.push_undo_snapshot();
        let id = self.project.photo_pool.add_asset(
            p.to_path_buf(),
            loaded.meta.width,
            loaded.meta.height,
            loaded.meta.color_space,
            loaded.meta.icc_profile_name,
        );
        self.loaded_images
            .insert(id, (loaded.buffer, loaded.meta.color_space));
        Ok(id)
    }

    /// Reloads all existing photo pool assets from disk into the 16-bit image cache.
    pub fn reload_pool_images(&mut self) {
        for (id, asset) in &self.project.photo_pool.assets {
            if self.loaded_images.contains_key(id) {
                continue;
            }
            if let Ok(loaded) = load_image_file(&asset.path) {
                self.loaded_images
                    .insert(*id, (loaded.buffer, loaded.meta.color_space));
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Groups all commands of one edit gesture (a slider or frame drag, a run of wheel steps)
    /// into a single undo step: during gesture `Some(id)`, only the first command records a
    /// snapshot; a new id starts a new step. The UI sets this once per frame.
    pub fn set_undo_gesture(&mut self, gesture: Option<u64>) {
        if gesture != self.undo_gesture {
            self.undo_group_recorded = false;
        }
        self.undo_gesture = gesture;
    }

    pub fn undo(&mut self) -> bool {
        // Changes after an undo within the same gesture start a new step.
        self.undo_group_recorded = false;
        if let Some(prev) = self.undo_stack.pop() {
            let current = std::mem::replace(&mut self.project, prev);
            self.redo_stack.push(current);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        self.undo_group_recorded = false;
        if let Some(next) = self.redo_stack.pop() {
            let current = std::mem::replace(&mut self.project, next);
            self.undo_stack.push(current);
            true
        } else {
            false
        }
    }

    fn push_undo_snapshot(&mut self) {
        self.redo_stack.clear();
        if self.undo_gesture.is_some() && self.undo_group_recorded {
            return;
        }
        self.undo_group_recorded = self.undo_gesture.is_some();
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(self.project.clone());
        self.redo_stack.clear();
    }

    /// Executes a `ZineCommand` atomically (pushing an undo snapshot only when the command succeeds).
    pub fn execute(&mut self, cmd: ZineCommand) -> Result<(), EngineError> {
        let mut next = self.project.clone();
        apply_command(&mut next, cmd)?;
        // Text boxes new from templates get their style.
        next.link_text_styles(true);
        self.push_undo_snapshot();
        self.project = next;
        Ok(())
    }

    /// Renders a logical spread for preview or export.
    pub fn render_spread(
        &self,
        spread_index: usize,
        dpi: u32,
        for_screen_preview: bool,
    ) -> Result<lumaprint_color::ImageBuffer16, EngineError> {
        let paper = self
            .project
            .print_setup
            .paper_for_sheet(self.project.is_cover_spread(spread_index));
        let icc = load_optional_icc(paper)?;
        let buf = render_spread_16bit(
            &self.project,
            spread_index,
            &self.loaded_images,
            icc.as_ref(),
            dpi,
            for_screen_preview,
        )?;
        Ok(buf)
    }

    /// Renders a logical spread with explicit control over whether text is rasterized into the bitmap.
    pub fn render_spread_with_options(
        &self,
        spread_index: usize,
        dpi: u32,
        for_screen_preview: bool,
        include_text: bool,
    ) -> Result<lumaprint_color::ImageBuffer16, EngineError> {
        let paper = self
            .project
            .print_setup
            .paper_for_sheet(self.project.is_cover_spread(spread_index));
        let icc = load_optional_icc(paper)?;
        let buf = render_spread_16bit_with_options(
            &self.project,
            spread_index,
            &self.loaded_images,
            icc.as_ref(),
            dpi,
            for_screen_preview,
            include_text,
        )?;
        Ok(buf)
    }

    /// Renders all imposed sheet sides (`sheet_01_front.png`, `sheet_01_back.png`, ...) to `out_dir` as 8-bit PNGs with `pHYs` DPI metadata.
    pub fn render_all_sheets_to_dir(
        &self,
        out_dir: impl AsRef<Path>,
        dpi: u32,
    ) -> Result<Vec<PathBuf>, EngineError> {
        let dir = out_dir.as_ref();
        std::fs::create_dir_all(dir).map_err(|e| EngineError::Io(e.to_string()))?;
        let sheets = impose_saddle_stitch(self.project.page_count)?;
        let mut written = Vec::with_capacity(sheets.len() * 2);

        for sheet in &sheets {
            let paper = self
                .project
                .print_setup
                .paper_for_sheet(sheet.is_cover_sheet);
            let icc = load_optional_icc(paper)?;
            for side_pages in [sheet.front, sheet.back] {
                let solved = solve_sheet_side(&self.project, side_pages)?;
                let buf = render_sheet_side_16bit(
                    &self.project,
                    &solved,
                    &self.loaded_images,
                    icc.as_ref(),
                    dpi,
                    false,
                )?;
                let side_tag = match side_pages.side {
                    SheetSide::Front => "front",
                    SheetSide::Back => "back",
                };
                let role_tag = if side_pages.is_cover_sheet {
                    "cover"
                } else {
                    "inner"
                };
                let filename = format!(
                    "sheet_{:02}_{role_tag}_{side_tag}_p{}-p{}.png",
                    sheet.sheet_index + 1,
                    side_pages.left_page,
                    side_pages.right_page
                );
                let out_path = dir.join(filename);
                let rgb8 = buf.to_rgb8_vec();
                save_png8_with_dpi(buf.width, buf.height, &rgb8, dpi, &out_path)?;
                written.push(out_path);
            }
        }
        Ok(written)
    }

    /// Builds a `CupsSpoolRequest` for a sheet paper profile, automatically preventing double color management.
    /// The PPD page size of `paper`'s printer that matches the print sheet of the geometry
    /// (either orientation, ±1 mm), as code and label. `None` without a printer or a match.
    #[must_use]
    pub fn sheet_page_size(&self, paper: &PaperProfile) -> Option<(String, String)> {
        let printer = self
            .printers
            .iter()
            .find(|p| p.queue_name == paper.queue_name)?;
        let sheet = self.project.geometry.sheet_size;
        let (a, b) = (
            sheet.width_mm.min(sheet.height_mm),
            sheet.width_mm.max(sheet.height_mm),
        );
        printer
            .capabilities
            .page_sizes
            .iter()
            // Borderless variants are chosen when sending (`set_sheet_raster_options`).
            .filter(|c| !c.code.contains('.'))
            .find(|c| {
                printer
                    .capabilities
                    .resolve_page_size_mm(&c.code)
                    .is_some_and(|sz| {
                        let (w, h) = (sz.width_mm.min(sz.height_mm), sz.width_mm.max(sz.height_mm));
                        (w - a).abs() <= 1.0 && (h - b).abs() <= 1.0
                    })
            })
            .map(|c| (c.code.clone(), c.label.clone()))
    }

    /// The `lp` request for one sheet side rendered at `dpi`: options of `paper`, borderless page
    /// size and raster options as LumaPrint sends them ([`set_sheet_raster_options`]).
    pub fn build_cups_request(
        &self,
        paper: &PaperProfile,
        job_title: String,
        dpi: u32,
    ) -> CupsSpoolRequest {
        let printer = self
            .printers
            .iter()
            .find(|p| p.queue_name == paper.queue_name);
        let driver_color_control = printer
            .map(|p| p.capabilities.driver_color_control)
            .unwrap_or(DriverColorControl::EpsonEscpr {
                supports_advanced_bw: true,
            });

        let extra_options = BTreeMap::new();
        let app_manages_color = paper.icc_profile_path.is_some() || paper.abw.is_some();
        let caps = printer.map(|p| &p.capabilities);
        // The resolution as a choice of the driver: a generic code (e.g. "5760x1440dpi") maps
        // to the driver's keyword (e.g. "CarbonBlack"), an unknown one to the default.
        let resolution = caps
            .and_then(|c| {
                let find = |code: &str| {
                    c.resolutions
                        .iter()
                        .find(|r| r.code.eq_ignore_ascii_case(code))
                        .map(|r| r.code.clone())
                };
                find(&paper.resolution)
                    .or_else(|| {
                        lumaprint_doc::PrintQuality::from_cups_resolution_code(&paper.resolution)
                            .and_then(|q| q.ppd_choice_aliases().iter().find_map(|a| find(a)))
                    })
                    .or_else(|| (!c.resolutions.is_empty()).then(|| c.default_resolution()))
            })
            .unwrap_or_else(|| paper.resolution.clone());
        let overcoat =
            matches!(driver_color_control, DriverColorControl::EpsonEscpr { .. }).then(|| {
                String::from(if paper.detailed.black_enhance_overcoat {
                    "On"
                } else {
                    "Off"
                })
            });

        let mut req = CupsSpoolRequest {
            queue_name: paper.queue_name.clone(),
            job_title,
            copies: 1,
            page_size: self
                .sheet_page_size(paper)
                .map_or_else(|| paper.cups_page_size.clone(), |(code, _)| code),
            media_type: paper.media_type.clone(),
            input_slot: paper.input_slot.clone(),
            resolution,
            resolution_option_key: caps.map_or_else(
                || paper.resolution_option_key.clone(),
                |c| c.resolution_option_key.clone(),
            ),
            borderless: self.project.geometry.printer_margin_mm <= 0.01,
            // The driver's borderless option (e.g. Gutenprint's `StpFullBleed`), as LumaPrint sends it.
            borderless_option_key: caps.and_then(|c| c.borderless_option_key.clone()),
            app_manages_color,
            driver_color_control,
            user_media_id: paper.user_media_id,
            print_duty: None,
            drying_time: paper.drying_time,
            bottom_edge_priority: paper.detailed.bottom_edge_priority.then_some(true),
            rubbing_reduction: None,
            overcoat,
            extra_options,
        };
        let ppd_page_sizes = printer
            .map(|p| p.capabilities.page_sizes.as_slice())
            .unwrap_or_default();
        set_sheet_raster_options(&mut req, ppd_page_sizes, dpi);
        req
    }

    /// Executes one guided manual duplex print pass (`CoverFront`, `CoverBack`, `InnerFronts`, `InnerBacks`).
    /// When `dry_run` is `true`, returns the exact `lp` command-line arguments without invoking `lp`.
    pub fn execute_print_pass(
        &self,
        pass_kind: PrintPassKind,
        dry_run: bool,
    ) -> Result<Vec<String>, EngineError> {
        let passes = build_print_passes(&self.project)?;
        let pass = passes
            .into_iter()
            .find(|p| p.kind == pass_kind)
            .ok_or(EngineError::PrintPassNotAvailable(pass_kind))?;

        let paper = self
            .project
            .print_setup
            .paper_for_sheet(pass.is_cover_paper);
        if paper.queue_name.trim().is_empty() && !dry_run {
            return Err(EngineError::NoPrinterConfigured);
        }

        if !dry_run {
            // Before rendering: an unreachable printer fails at once, not after the first sheet.
            let known_uri = self
                .printers
                .iter()
                .find(|p| p.queue_name == paper.queue_name)
                .map(|p| p.device_uri.as_str());
            verify_printer_reachable(&paper.queue_name, known_uri)?;
        }
        let icc = load_optional_icc(paper)?;
        let dpi = paper.render_dpi.max(150);
        let temp_dir = tempfile::tempdir().map_err(|e| EngineError::Io(e.to_string()))?;
        let mut results = Vec::with_capacity(pass.sheet_sides.len());
        // The back sides move by the offset measured for this printer and paper size.
        let mut project = self.project.clone();
        let turn = self.turns_onto_page(paper);
        let (px, py) = self.duplex_offset_for(paper);
        // The offset is measured on the paper as it comes out of the printer; on a sheet that is
        // turned clockwise onto the page, page x is sheet -y and page y is sheet x.
        project.print_setup.duplex_offset_mm = if turn { (py, -px) } else { (px, py) };

        for side_pages in &pass.sheet_sides {
            let solved = solve_sheet_side(&project, *side_pages)?;
            let job_title = format!(
                "{} - {:?} S{} (p{}/p{})",
                self.project.title,
                pass_kind,
                side_pages.sheet_index + 1,
                side_pages.left_page,
                side_pages.right_page
            );
            let req = self.build_cups_request(paper, job_title, dpi);
            let spool_path = temp_dir.path().join(format!(
                "sheet_{}_{:?}.png",
                side_pages.sheet_index + 1,
                side_pages.side
            ));

            if dry_run {
                let args = build_lp_command_args(&req, &spool_path);
                results.push(format!("lp {}", args.join(" ")));
            } else {
                let buf = render_sheet_side_16bit(
                    &project,
                    &solved,
                    &self.loaded_images,
                    icc.as_ref(),
                    dpi,
                    false,
                )?;
                let buf = if turn {
                    rotate_buffer_90_cw(&buf)?
                } else {
                    buf
                };
                save_spool_png(&buf, &req, dpi, &spool_path)?;
                let job_id = submit_cups_job(&req, &spool_path)?;
                results.push(job_id);
            }
        }

        Ok(results)
    }

    /// Key of the measured duplex offset for `paper`: printer queue and PPD page size of the
    /// sheet (or the sheet size in mm without a matching one).
    #[must_use]
    pub fn duplex_offset_key(&self, paper: &PaperProfile) -> (String, String) {
        let size = self.sheet_page_size(paper).map_or_else(
            || {
                let s = self.project.geometry.sheet_size;
                format!("{:.0}x{:.0}mm", s.width_mm, s.height_mm)
            },
            |(code, _)| code,
        );
        (paper.queue_name.clone(), size)
    }

    /// The duplex offset the back sides on `paper` move by: the one measured for its printer and
    /// paper size, else the project's.
    #[must_use]
    pub fn duplex_offset_for(&self, paper: &PaperProfile) -> (f64, f64) {
        let (printer, size) = self.duplex_offset_key(paper);
        self.duplex_offsets
            .iter()
            .find(|o| o.printer == printer && o.paper_size == size)
            .map_or(self.project.print_setup.duplex_offset_mm, |o| o.offset_mm)
    }

    /// The paper the calibration sheet is printed on: the cover paper or the inner paper.
    fn calibration_paper(&self, cover: bool) -> &PaperProfile {
        self.project.print_setup.paper_for_sheet(cover)
    }

    /// Whether the sheet's orientation differs from the printer page's (a landscape sheet on a
    /// portrait page, as PPD page sizes are): LumaZine then turns it 90° clockwise before
    /// printing. Without a known page size the page is taken as portrait.
    #[must_use]
    pub fn turns_onto_page(&self, paper: &PaperProfile) -> bool {
        let sheet = self.project.geometry.sheet_size;
        let page = self.sheet_page_size(paper).and_then(|(code, _)| {
            self.printers
                .iter()
                .find(|p| p.queue_name == paper.queue_name)
                .and_then(|p| p.capabilities.resolve_page_size_mm(&code))
        });
        let page_landscape = page.is_some_and(|p| p.width_mm > p.height_mm);
        (sheet.width_mm > sheet.height_mm) != page_landscape
    }

    /// The printer page the calibration sheet is drawn on: the sheet in the page's orientation.
    fn calibration_page(&self, paper: &PaperProfile) -> lumaprint_geom::SizeMm {
        let sheet = self.project.geometry.sheet_size;
        if self.turns_onto_page(paper) {
            lumaprint_geom::SizeMm {
                width_mm: sheet.height_mm,
                height_mm: sheet.width_mm,
            }
        } else {
            sheet
        }
    }

    /// The instructions printed on one side of the duplex calibration sheet for the cover or
    /// inner paper, in the UI language (English where no translation is registered, as in the
    /// CLI). Everything refers to the paper as it comes out of the printer.
    pub fn duplex_calibration_text(&self, is_back: bool, cover: bool) -> CalibrationText {
        let paper = self.calibration_paper(cover);
        let page = self.calibration_page(paper);
        let turned = self.turns_onto_page(paper);
        if is_back {
            let (x, y) = self.duplex_offset_for(paper);
            // Turned onto the page, the booklet's turn mirrors the page's up and down: the
            // arrows of front and back point opposite ways when the sheet lies right.
            let arrows = if turned {
                tr!(
                    "Seen through the paper, the arrow of side 1 must point the opposite way to this one – otherwise the sheet was turned over the wrong way."
                )
            } else {
                tr!(
                    "Seen through the paper, the arrow of side 1 must point the same way as this one – otherwise the sheet was turned over the wrong way."
                )
            };
            CalibrationText {
                heading: tr!("Duplex calibration · side 2 (back)").to_string(),
                lines: vec![
                    tr!("Hold the sheet against the light with this side facing you, text upright.").to_string(),
                    arrows.to_string(),
                    tr!("At the centre cross, read how far the red cross lies from the black one (ticks: 1 mm).").to_string(),
                    tr!("Red is right of black: reduce X by that much, left of it: increase X. Red is below black: reduce Y, above it: increase Y.").to_string(),
                    tr!(
                        "Duplex offset of this print: X {x} mm, Y {y} mm",
                        x = format!("{x:+.1}"),
                        y = format!("{y:+.1}")
                    ),
                    tr!("Enter the new offset under Settings → Duplex calibration and repeat with a new sheet until the crosses meet.").to_string(),
                ],
            }
        } else {
            // Turning around the short edge of a portrait page (or the long edge of a landscape
            // one) swaps top and bottom: the edge printed first now goes in last.
            let top_over_bottom = match self.project.print_setup.duplex_flip {
                DuplexFlip::ShortEdge => page.width_mm <= page.height_mm,
                DuplexFlip::LongEdge => page.width_mm > page.height_mm,
            };
            let turn = if top_over_bottom {
                tr!(
                    "Turn the sheet over top to bottom: the edge the arrow points to goes into the printer last."
                )
            } else {
                tr!(
                    "Turn the sheet over left to right: the edge the arrow points to goes into the printer first again."
                )
            };
            CalibrationText {
                heading: tr!("Duplex calibration · side 1 (front)").to_string(),
                lines: vec![
                    tr!("The arrow points to the top edge: it is printed first and comes out of the printer first.").to_string(),
                    tr!("Let this side dry.").to_string(),
                    turn.to_string(),
                    tr!("Then print side 2 on it.").to_string(),
                ],
            }
        }
    }

    /// One side of the duplex calibration sheet for the cover or inner paper at `dpi`, drawn on
    /// the printer page as it comes out of the printer (no further turn when printing). The
    /// back moves by the offset of that paper's printer and size and turns 180° for a long-edge
    /// flip, like the zine's backs.
    pub fn render_duplex_calibration_side(
        &self,
        is_back: bool,
        cover: bool,
        dpi: u32,
    ) -> Result<lumaprint_color::ImageBuffer16, EngineError> {
        let paper = self.calibration_paper(cover);
        let text = self.duplex_calibration_text(is_back, cover);
        let mut setup = self.project.print_setup.clone();
        setup.duplex_offset_mm = self.duplex_offset_for(paper);
        Ok(render_duplex_calibration_sheet_16bit(
            CalibrationSide {
                sheet_size_mm: self.calibration_page(paper),
                is_back,
                back_placement: back_side_placement(&setup),
                text: &text,
            },
            dpi,
        )?)
    }

    /// Renders front and back duplex calibration target PNGs (for the inner paper) to `out_dir`.
    pub fn export_duplex_calibration_sheets(
        &self,
        out_dir: impl AsRef<Path>,
        dpi: u32,
    ) -> Result<(PathBuf, PathBuf), EngineError> {
        let dir = out_dir.as_ref();
        std::fs::create_dir_all(dir).map_err(|e| EngineError::Io(e.to_string()))?;
        let front_path = dir.join("duplex_calibration_front.png");
        let back_path = dir.join("duplex_calibration_back.png");
        for (is_back, path) in [(false, &front_path), (true, &back_path)] {
            let buf = self.render_duplex_calibration_side(is_back, false, dpi)?;
            save_png8_with_dpi(buf.width, buf.height, &buf.to_rgb8_vec(), dpi, path)?;
        }
        Ok((front_path, back_path))
    }

    /// Prints one side of the duplex calibration sheet on the cover or inner paper, through the
    /// same print path and printer settings as the zine's sheets (no ICC transform: black and
    /// red marks). With `dry_run`, returns the `lp` command instead of printing.
    pub fn print_duplex_calibration(
        &self,
        is_back: bool,
        cover: bool,
        dry_run: bool,
    ) -> Result<String, EngineError> {
        let paper = self.calibration_paper(cover);
        if paper.queue_name.trim().is_empty() && !dry_run {
            return Err(EngineError::NoPrinterConfigured);
        }
        let dpi = paper.render_dpi.max(150);
        let side = if is_back { 2 } else { 1 };
        let req = self.build_cups_request(
            paper,
            format!("{} - duplex calibration side {side}", self.project.title),
            dpi,
        );
        let temp_dir = tempfile::tempdir().map_err(|e| EngineError::Io(e.to_string()))?;
        let spool_path = temp_dir
            .path()
            .join(format!("duplex_calibration_{side}.png"));
        if dry_run {
            return Ok(format!(
                "lp {}",
                build_lp_command_args(&req, &spool_path).join(" ")
            ));
        }
        let known_uri = self
            .printers
            .iter()
            .find(|p| p.queue_name == paper.queue_name)
            .map(|p| p.device_uri.as_str());
        verify_printer_reachable(&paper.queue_name, known_uri)?;
        let buf = self.render_duplex_calibration_side(is_back, cover, dpi)?;
        save_spool_png(&buf, &req, dpi, &spool_path)?;
        Ok(submit_cups_job(&req, &spool_path)?)
    }
}

/// Saves a whole rendered sheet as the PNG sent to CUPS. With a margin (not borderless) only the
/// PPD's imageable area goes out, as in LumaPrint ([`bordered_spool_crop`]): the full sheet is
/// larger, and CUPS would spread it over several pages and shift it by the margin.
fn save_spool_png(
    buf: &lumaprint_color::ImageBuffer16,
    req: &CupsSpoolRequest,
    dpi: u32,
    path: &Path,
) -> Result<(), EngineError> {
    let crop = if req.extra_options.contains_key("ppi") && !req.borderless {
        bordered_spool_crop(&req.page_size, buf.width, buf.height, dpi)
    } else {
        None
    };
    let rgb8 = buf.to_rgb8_vec();
    match crop {
        Some((x0, y0, w, h)) => {
            let mut out = Vec::with_capacity(w as usize * h as usize * 3);
            for y in y0..y0 + h {
                let start = (y as usize * buf.width as usize + x0 as usize) * 3;
                out.extend_from_slice(&rgb8[start..start + w as usize * 3]);
            }
            save_png8_with_dpi(w, h, &out, dpi, path)?;
        }
        None => save_png8_with_dpi(buf.width, buf.height, &rgb8, dpi, path)?,
    }
    Ok(())
}

fn load_optional_icc(paper: &PaperProfile) -> Result<Option<IccProfile>, EngineError> {
    if let Some(ref path) = paper.icc_profile_path {
        let prof = IccProfile::from_file(path)?;
        Ok(Some(prof))
    } else {
        Ok(None)
    }
}

fn apply_command(project: &mut ZineProject, cmd: ZineCommand) -> Result<(), EngineError> {
    match cmd {
        ZineCommand::SetTitle(title) => {
            project.title = title;
        }
        ZineCommand::SetGeometry(geom) => {
            // Re-validate geometry
            let validated = ZineGeometry::new(
                geom.sheet_size,
                geom.trim_size,
                geom.bleed_mm,
                geom.printer_margin_mm,
            )?;
            project.geometry = validated;
        }
        ZineCommand::AddPages4 => {
            project.add_four_pages();
        }
        ZineCommand::RemovePages4 => {
            project.remove_four_pages()?;
        }
        ZineCommand::MoveSpread { from, to } => {
            project.move_spread(from, to)?;
        }
        ZineCommand::SetGutterRule(rule) => {
            project.gutter_rule = rule;
        }
        ZineCommand::SetDefaultMargins(margins) => {
            project.default_margins = margins;
        }
        ZineCommand::ApplyPageTemplate {
            spread_index,
            side,
            template,
        } => {
            apply_page_template(project, spread_index, side, template)?;
        }
        ZineCommand::ApplySpreadTemplate {
            spread_index,
            template,
        } => {
            apply_spread_template(project, spread_index, template)?;
        }
        ZineCommand::ResizeImageSlot {
            spread_index,
            slot_id,
            new_grid,
        } => {
            resize_image_slot_on_grid(project, spread_index, slot_id, new_grid)?;
        }
        ZineCommand::MoveVerticalDivider {
            spread_index,
            old_col,
            new_col,
        } => {
            move_vertical_divider(project, spread_index, old_col, new_col)?;
        }
        ZineCommand::AssignPhoto {
            spread_index,
            slot_id,
            asset_id,
        } => {
            let default_fit = project.default_image_fit;
            let spread =
                project
                    .spreads
                    .get_mut(spread_index)
                    .ok_or(EngineError::SlotNotFound {
                        spread_index,
                        slot_id,
                    })?;
            let slot = spread
                .find_image_slot_mut(slot_id)
                .ok_or(EngineError::SlotNotFound {
                    spread_index,
                    slot_id,
                })?;
            slot.asset_id = asset_id;
            if asset_id.is_some() {
                slot.fit = default_fit;
                slot.pan_x = 0.0;
                slot.pan_y = 0.0;
                slot.zoom = 1.0;
            }
        }
        ZineCommand::SwapSlotPhotos {
            a_spread,
            a_slot,
            b_spread,
            b_slot,
        } => {
            let asset_a = project
                .spreads
                .get(a_spread)
                .and_then(|s| s.find_image_slot(a_slot))
                .ok_or(EngineError::SlotNotFound {
                    spread_index: a_spread,
                    slot_id: a_slot,
                })?
                .asset_id;
            let asset_b = project
                .spreads
                .get(b_spread)
                .and_then(|s| s.find_image_slot(b_slot))
                .ok_or(EngineError::SlotNotFound {
                    spread_index: b_spread,
                    slot_id: b_slot,
                })?
                .asset_id;

            if let Some(sa) = project
                .spreads
                .get_mut(a_spread)
                .and_then(|s| s.find_image_slot_mut(a_slot))
            {
                sa.asset_id = asset_b;
            }
            if let Some(sb) = project
                .spreads
                .get_mut(b_spread)
                .and_then(|s| s.find_image_slot_mut(b_slot))
            {
                sb.asset_id = asset_a;
            }
        }
        ZineCommand::SetAllPhotosFit(fit) => {
            for slot in project
                .spreads
                .iter_mut()
                .flat_map(|s| &mut s.image_slots)
                .filter(|s| s.asset_id.is_some())
            {
                slot.fit = fit;
                slot.pan_x = 0.0;
                slot.pan_y = 0.0;
                slot.zoom = 1.0;
            }
        }
        ZineCommand::RemoveAllPhotosFromFrames => {
            for slot in project.spreads.iter_mut().flat_map(|s| &mut s.image_slots) {
                slot.asset_id = None;
            }
        }
        ZineCommand::UpdateSlotCrop {
            spread_index,
            slot_id,
            fit,
            pan_x,
            pan_y,
            zoom,
            rotation_quarter_turns,
            flip_horizontal,
            flip_vertical,
        } => {
            let spread =
                project
                    .spreads
                    .get_mut(spread_index)
                    .ok_or(EngineError::SlotNotFound {
                        spread_index,
                        slot_id,
                    })?;
            let slot = spread
                .find_image_slot_mut(slot_id)
                .ok_or(EngineError::SlotNotFound {
                    spread_index,
                    slot_id,
                })?;
            slot.fit = fit;
            slot.pan_x = pan_x.clamp(-1.0, 1.0);
            slot.pan_y = pan_y.clamp(-1.0, 1.0);
            slot.zoom = zoom.clamp(1.0, 8.0);
            slot.rotation_quarter_turns = rotation_quarter_turns % 4;
            slot.flip_horizontal = flip_horizontal;
            slot.flip_vertical = flip_vertical;
        }
        ZineCommand::SetSlotAlign {
            spread_index,
            slot_id,
            align,
        } => {
            let slot = project
                .spreads
                .get_mut(spread_index)
                .and_then(|s| s.find_image_slot_mut(slot_id))
                .ok_or(EngineError::SlotNotFound {
                    spread_index,
                    slot_id,
                })?;
            slot.align = align;
        }
        ZineCommand::SetTextSlotStyle {
            spread_index,
            slot_id,
            style,
        } => {
            let format = project
                .text_style(style)
                .map(|s| s.format.clone())
                .ok_or(EngineError::TextStyleNotFound(style))?;
            let slot = project
                .spreads
                .get_mut(spread_index)
                .and_then(|s| s.find_text_slot_mut(slot_id))
                .ok_or(EngineError::SlotNotFound {
                    spread_index,
                    slot_id,
                })?;
            slot.style = Some(style);
            slot.set_format(format);
        }
        ZineCommand::UpdateTextStyle { style, format } => {
            project.update_text_style(style, format);
        }
        ZineCommand::AddTextStyle {
            name,
            format,
            assign_to,
        } => {
            let id = project.add_text_style(name, format);
            if let Some((spread_index, slot_id)) = assign_to
                && let Some(slot) = project
                    .spreads
                    .get_mut(spread_index)
                    .and_then(|s| s.find_text_slot_mut(slot_id))
            {
                slot.style = Some(id);
            }
        }
        ZineCommand::RenameTextStyle { style, name } => {
            if let Some(s) = project.text_styles.iter_mut().find(|s| s.id == style) {
                s.name = name;
            }
        }
        ZineCommand::RemoveTextStyle(style) => {
            project.remove_text_style(style);
        }
        ZineCommand::SetTextSlotFormat {
            spread_index,
            slot_id,
            format,
        } => {
            let slot = project
                .spreads
                .get_mut(spread_index)
                .and_then(|s| s.find_text_slot_mut(slot_id))
                .ok_or(EngineError::SlotNotFound {
                    spread_index,
                    slot_id,
                })?;
            slot.set_format(format);
        }
        ZineCommand::UpdateTextSlot {
            spread_index,
            slot_id,
            text,
            visible,
        } => {
            let spread =
                project
                    .spreads
                    .get_mut(spread_index)
                    .ok_or(EngineError::SlotNotFound {
                        spread_index,
                        slot_id,
                    })?;
            let tslot = spread
                .find_text_slot_mut(slot_id)
                .ok_or(EngineError::SlotNotFound {
                    spread_index,
                    slot_id,
                })?;
            tslot.text = text;
            tslot.visible = visible;
        }
        ZineCommand::SetCoverPaper(paper) => {
            project.print_setup.cover_paper = paper;
        }
        ZineCommand::SetInnerPaper(paper) => {
            project.print_setup.inner_paper = paper;
        }
        ZineCommand::SetDuplexOffset { dx_mm, dy_mm } => {
            project.print_setup.duplex_offset_mm = (dx_mm, dy_mm);
        }
        ZineCommand::SetMarkMode(mode) => {
            project.print_setup.mark_mode = mode;
        }
        ZineCommand::AutoDistributePoolImages { only_unassigned } => {
            let default_fit = project.default_image_fit;
            let usage = project.photo_usage_counts();
            let mut candidates: Vec<AssetId> = project
                .photo_pool
                .assets
                .keys()
                .copied()
                .filter(|id| !only_unassigned || usage.get(id).copied().unwrap_or(0) == 0)
                .collect();
            let mut cand_iter = candidates.drain(..);
            'outer: for spread in &mut project.spreads {
                for slot in &mut spread.image_slots {
                    if slot.asset_id.is_none() {
                        if let Some(asset_id) = cand_iter.next() {
                            slot.asset_id = Some(asset_id);
                            slot.fit = default_fit;
                            slot.pan_x = 0.0;
                            slot.pan_y = 0.0;
                            slot.zoom = 1.0;
                        } else {
                            break 'outer;
                        }
                    }
                }
            }
        }
        ZineCommand::RemovePhotoFromPool(asset_id) => {
            project.photo_pool.assets.remove(&asset_id);
            for spread in &mut project.spreads {
                for slot in &mut spread.image_slots {
                    if slot.asset_id == Some(asset_id) {
                        slot.asset_id = None;
                    }
                }
            }
        }
        ZineCommand::AddImageSlot { spread_index, grid } => {
            validate_grid_rect(grid, project.page_grid_cols, project.page_grid_rows)?;
            if grid.crosses_gutter(project.page_grid_cols)
                && !is_gutter_crossing_allowed(project, spread_index)
            {
                return Err(GridError::GutterCrossingForbidden {
                    spread_index,
                    rule: project.gutter_rule,
                }
                .into());
            }
            let default_fit = project.default_image_fit;
            let id = project.alloc_slot_id();
            if let Some(spread) = project.spreads.get_mut(spread_index) {
                let mut slot = ImageSlot::empty(id, grid);
                slot.fit = default_fit;
                spread.image_slots.push(slot);
            }
        }
        ZineCommand::AddTextSlot {
            spread_index,
            role,
            grid,
            text,
        } => {
            validate_grid_rect(grid, project.page_grid_cols, project.page_grid_rows)?;
            let id = project.alloc_slot_id();
            if let Some(spread) = project.spreads.get_mut(spread_index) {
                spread.text_slots.push(TextSlot::new(id, role, grid, text));
            }
        }
        ZineCommand::ResizeTextSlot {
            spread_index,
            slot_id,
            new_grid,
        } => {
            resize_text_slot_on_grid(project, spread_index, slot_id, new_grid)?;
        }
        ZineCommand::RemoveSlot {
            spread_index,
            slot_id,
        } => {
            if let Some(spread) = project.spreads.get_mut(spread_index) {
                spread.image_slots.retain(|s| s.id != slot_id);
                spread.text_slots.retain(|t| t.id != slot_id);
            }
        }
        ZineCommand::ConvertImageSlotToText {
            spread_index,
            slot_id,
            text,
        } => {
            // A free text frame starts as body text.
            let body = project.text_style(BODY_TEXT_STYLE).cloned();
            if let Some(spread) = project.spreads.get_mut(spread_index)
                && let Some(i) = spread
                    .image_slots
                    .iter()
                    .position(|s| s.id == slot_id && s.asset_id.is_none())
            {
                let grid = spread.image_slots.remove(i).grid;
                let mut slot = TextSlot::new(slot_id, TextSlotRole::Caption, grid, text);
                if let Some(style) = &body {
                    slot.style = Some(style.id);
                    slot.set_format(style.format.clone());
                }
                spread.text_slots.push(slot);
            }
        }
        ZineCommand::ConvertTextSlotToImage {
            spread_index,
            slot_id,
        } => {
            let default_fit = project.default_image_fit;
            let Some(grid) = project
                .spreads
                .get(spread_index)
                .and_then(|s| s.find_text_slot(slot_id))
                .filter(|t| t.text.trim().is_empty())
                .map(|t| t.grid)
            else {
                return Ok(());
            };
            if grid.crosses_gutter(project.page_grid_cols)
                && !is_gutter_crossing_allowed(project, spread_index)
            {
                return Err(GridError::GutterCrossingForbidden {
                    spread_index,
                    rule: project.gutter_rule,
                }
                .into());
            }
            if let Some(spread) = project.spreads.get_mut(spread_index) {
                spread.text_slots.retain(|t| t.id != slot_id);
                let mut slot = ImageSlot::empty(slot_id, grid);
                slot.fit = default_fit;
                spread.image_slots.push(slot);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a margin only the PPD's imageable area goes to CUPS (as in LumaPrint); the whole A4
    /// sheet would be larger and CUPS would spread it over several pages.
    #[test]
    fn bordered_sheets_are_sent_without_the_ppd_margin() {
        let mut session = ZineSession::new(
            ZineProject::new("Crop", ZineGeometry::default(), 8).expect("project"),
        );
        session.project.geometry.printer_margin_mm = 3.0;
        let dpi = 72;
        let paper = session.project.print_setup.inner_paper.clone();
        let mut req = session.build_cups_request(&paper, String::from("t"), dpi);
        req.page_size = String::from("A4");
        assert!(!req.borderless);
        let sheet = session
            .render_duplex_calibration_side(false, false, dpi)
            .expect("sheet");
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("spool.png");
        save_spool_png(&sheet, &req, dpi, &path).expect("save");
        let sent = load_image_file(&path).expect("load").buffer;
        let (short, long) = lumaprint_cups::ppd_max_imageable_dots("A4", dpi).expect("A4");
        // The calibration sheet is drawn on the portrait page.
        assert_eq!((sent.width, sent.height), (short, long));
        assert!(sent.width < sheet.width && sent.height < sheet.height);

        // Borderless: the whole sheet.
        req.borderless = true;
        save_spool_png(&sheet, &req, dpi, &path).expect("save");
        let sent = load_image_file(&path).expect("load").buffer;
        assert_eq!((sent.width, sent.height), (sheet.width, sheet.height));
    }

    /// The back sides use the offset measured for the paper's printer and size; without one,
    /// the project's.
    #[test]
    fn the_duplex_offset_follows_printer_and_paper_size() {
        let mut session = ZineSession::new(
            ZineProject::new("Offsets", ZineGeometry::default(), 8).expect("project"),
        );
        session.project.print_setup.duplex_offset_mm = (0.5, 0.5);
        let mut paper = session.project.print_setup.inner_paper.clone();
        paper.queue_name = String::from("P900");
        let (printer, size) = session.duplex_offset_key(&paper);
        assert_eq!((printer.as_str(), size.as_str()), ("P900", "297x210mm"));
        assert_eq!(session.duplex_offset_for(&paper), (0.5, 0.5));
        session.duplex_offsets.push(DuplexOffset {
            printer: String::from("P900"),
            paper_size: String::from("297x210mm"),
            offset_mm: (1.5, -0.7),
        });
        assert_eq!(session.duplex_offset_for(&paper), (1.5, -0.7));
        paper.queue_name = String::from("Other");
        assert_eq!(session.duplex_offset_for(&paper), (0.5, 0.5));
    }

    /// The calibration sheet is drawn on the portrait page, the zine sheet (A4 landscape) is
    /// turned onto it clockwise when printing; with a long-edge flip both backs also turn 180°.
    /// An offset measured on the page must move the zine back's spread exactly as it moves the
    /// calibration back's centre cross, or the measured offset would be wrong for the zine.
    #[test]
    fn the_calibration_back_lands_like_the_zine_backs() {
        let mut session = ZineSession::new(
            ZineProject::new("Duplex", ZineGeometry::default(), 8).expect("project"),
        );
        session.project.print_setup.duplex_flip = DuplexFlip::LongEdge;
        // Measured on the page: 3 mm to the right.
        session.project.print_setup.duplex_offset_mm = (3.0, 0.0);
        let paper = session.project.print_setup.inner_paper.clone();
        assert!(session.turns_onto_page(&paper));

        // The zine back as the print pass places it (offset turned into sheet coordinates).
        let (px, py) = session.duplex_offset_for(&paper);
        let mut project = session.project.clone();
        project.print_setup.duplex_offset_mm = (py, -px);
        let sheets = impose_saddle_stitch(8).expect("impose");
        let zine_back = solve_sheet_side(&project, sheets[0].back).expect("back");
        assert!(zine_back.rotate_180);
        // Centre of the spread on the sheet; turned 180° on the sheet, then clockwise onto the
        // page, its sheet y becomes the page x.
        let centre_y = zine_back.left_trim_mm.y_mm + zine_back.left_trim_mm.height_mm * 0.5;
        let page_x = centre_y;

        let dpi = 100;
        let back = session
            .render_duplex_calibration_side(true, false, dpi)
            .expect("calibration back");
        assert_eq!(back.width, lumaprint_geom::mm_to_dots(210.0, dpi) as u32);
        // The centre cross's vertical arm, 6 mm above the centre (clear of the arrow, which
        // the 180° turn put into the lower half).
        let y = lumaprint_geom::mm_to_dots(148.5 - 6.0, dpi) as u32;
        // ±1 px: turning the buffer mirrors the rounding of the 1 px line.
        let inked = |x_mm: f64| {
            let x = lumaprint_geom::mm_to_dots(x_mm, dpi);
            (x - 1..=x + 1).any(|x| back.get_pixel(x as u32, y).is_some_and(|px| px.g < 50000))
        };
        assert!((page_x - 102.0).abs() < 1e-6, "zine spread at {page_x}");
        assert!(inked(page_x), "cross not where the zine's spread lands");
        assert!(!inked(105.0 + 3.0), "offset applied the wrong way round");
    }

    #[test]
    fn empty_frames_convert_between_image_and_text() {
        let proj = ZineProject::new("Convert", ZineGeometry::default(), 8).expect("valid");
        let mut session = ZineSession::new(proj);
        let grid = GridRect::new(1, 1, 3, 2);
        session
            .execute(ZineCommand::AddImageSlot {
                spread_index: 1,
                grid,
            })
            .expect("add");
        let id = session.project.spreads[1]
            .image_slots
            .last()
            .expect("slot")
            .id;
        session
            .execute(ZineCommand::ConvertImageSlotToText {
                spread_index: 1,
                slot_id: id,
                text: "Hallo".into(),
            })
            .expect("to text");
        let spread = &session.project.spreads[1];
        assert!(spread.find_image_slot(id).is_none());
        let text = spread.find_text_slot(id).expect("text slot");
        assert_eq!((text.text.as_str(), text.grid), ("Hallo", grid));

        // A text frame with text stays.
        session
            .execute(ZineCommand::ConvertTextSlotToImage {
                spread_index: 1,
                slot_id: id,
            })
            .expect("no-op");
        assert!(session.project.spreads[1].find_text_slot(id).is_some());

        session
            .execute(ZineCommand::UpdateTextSlot {
                spread_index: 1,
                slot_id: id,
                text: String::new(),
                visible: true,
            })
            .expect("clear");
        session
            .execute(ZineCommand::ConvertTextSlotToImage {
                spread_index: 1,
                slot_id: id,
            })
            .expect("to image");
        let spread = &session.project.spreads[1];
        assert!(spread.find_text_slot(id).is_none());
        assert_eq!(spread.find_image_slot(id).expect("image slot").grid, grid);
    }

    #[test]
    fn text_style_commands() {
        let proj = ZineProject::new("Styles", ZineGeometry::default(), 8).expect("valid");
        let mut session = ZineSession::new(proj);
        for col in [0, 3] {
            session
                .execute(ZineCommand::AddTextSlot {
                    spread_index: 1,
                    role: TextSlotRole::Caption,
                    grid: GridRect::new(col, 0, 2, 1),
                    text: "x".into(),
                })
                .expect("add");
        }
        let ids: Vec<SlotId> = session.project.spreads[1]
            .text_slots
            .iter()
            .map(|t| t.id)
            .collect();
        let slot = |s: &ZineSession, i: usize| {
            s.project.spreads[1]
                .find_text_slot(ids[i])
                .cloned()
                .expect("slot")
        };
        let caption = slot(&session, 0).style.expect("new boxes get a style");

        // Box 0 gets bigger: it deviates; *update style* takes box 1 along.
        let mut format = slot(&session, 0).format();
        format.font_size_pt = 13.0;
        session
            .execute(ZineCommand::SetTextSlotFormat {
                spread_index: 1,
                slot_id: ids[0],
                format: format.clone(),
            })
            .expect("format");
        assert!(session.project.text_slot_deviates(&slot(&session, 0)));
        session
            .execute(ZineCommand::UpdateTextStyle {
                style: caption,
                format,
            })
            .expect("update");
        assert_eq!(slot(&session, 1).font_size_pt, 13.0);
        assert!(!session.project.text_slot_deviates(&slot(&session, 0)));
        assert!(session.undo());
        assert_eq!(slot(&session, 1).font_size_pt, 8.5);

        // A new style from box 1, then back to the caption style.
        session
            .execute(ZineCommand::AddTextStyle {
                name: "Mine".into(),
                format: slot(&session, 1).format(),
                assign_to: Some((1, ids[1])),
            })
            .expect("add style");
        let mine = slot(&session, 1).style.expect("style");
        assert_ne!(mine, caption);
        assert_eq!(
            session.project.text_style(mine).map(|s| s.name.as_str()),
            Some("Mine")
        );
        session
            .execute(ZineCommand::SetTextSlotStyle {
                spread_index: 1,
                slot_id: ids[1],
                style: caption,
            })
            .expect("set style");
        assert_eq!(slot(&session, 1).style, Some(caption));
    }

    #[test]
    fn one_gesture_is_one_undo_step() {
        let proj = ZineProject::new("Gesture Test", ZineGeometry::default(), 8).expect("valid");
        let mut session = ZineSession::new(proj);
        session
            .execute(ZineCommand::SetTitle("A".into()))
            .expect("title");
        // A slider drag: many commands in one gesture.
        session.set_undo_gesture(Some(1));
        for t in ["B", "C", "D"] {
            session
                .execute(ZineCommand::SetTitle(t.into()))
                .expect("title");
        }
        // Next gesture.
        session.set_undo_gesture(Some(2));
        session
            .execute(ZineCommand::SetTitle("E".into()))
            .expect("title");
        session.set_undo_gesture(None);

        assert!(session.undo());
        assert_eq!(session.project.title, "D");
        assert!(session.undo());
        assert_eq!(session.project.title, "A");
    }

    #[test]
    fn swap_photos_across_spreads_and_undo_redo_roundtrip() {
        let proj = ZineProject::new("Swap Test", ZineGeometry::default(), 8).expect("valid");
        let mut session = ZineSession::new(proj);

        session
            .execute(ZineCommand::ApplyPageTemplate {
                spread_index: 0,
                side: PageSide::Right,
                template: BuiltinTemplate::SingleClassic,
            })
            .expect("cover");
        session
            .execute(ZineCommand::ApplyPageTemplate {
                spread_index: 1,
                side: PageSide::Left,
                template: BuiltinTemplate::SingleClassic,
            })
            .expect("inner");

        let slot_a = session.project.spreads[0].image_slots[0].id;
        let slot_b = session.project.spreads[1].image_slots[0].id;

        session
            .execute(ZineCommand::AssignPhoto {
                spread_index: 0,
                slot_id: slot_a,
                asset_id: Some(AssetId(10)),
            })
            .expect("assign a");
        session
            .execute(ZineCommand::AssignPhoto {
                spread_index: 1,
                slot_id: slot_b,
                asset_id: Some(AssetId(20)),
            })
            .expect("assign b");

        // 1-click swap across spreads
        session
            .execute(ZineCommand::SwapSlotPhotos {
                a_spread: 0,
                a_slot: slot_a,
                b_spread: 1,
                b_slot: slot_b,
            })
            .expect("swap");
        assert_eq!(
            session.project.spreads[0].image_slots[0].asset_id,
            Some(AssetId(20))
        );
        assert_eq!(
            session.project.spreads[1].image_slots[0].asset_id,
            Some(AssetId(10))
        );

        // Undo restores exact prior state
        assert!(session.undo());
        assert_eq!(
            session.project.spreads[0].image_slots[0].asset_id,
            Some(AssetId(10))
        );
        assert_eq!(
            session.project.spreads[1].image_slots[0].asset_id,
            Some(AssetId(20))
        );

        // Redo re-applies swap
        assert!(session.redo());
        assert_eq!(
            session.project.spreads[0].image_slots[0].asset_id,
            Some(AssetId(20))
        );
        assert_eq!(
            session.project.spreads[1].image_slots[0].asset_id,
            Some(AssetId(10))
        );
    }

    #[test]
    fn dry_run_print_passes_separate_cover_and_inner_profiles_without_double_cms() {
        let mut proj = ZineProject::new("Dual Paper", ZineGeometry::default(), 8).expect("valid");
        proj.print_setup.inner_paper.queue_name = String::from("Epson_SC_P900");
        proj.print_setup.inner_paper.media_type = String::from("VelvetFineArt");
        proj.print_setup.inner_paper.user_media_id = Some(2);
        proj.print_setup.inner_paper.icc_profile_path =
            Some(PathBuf::from("/usr/local/share/color/icc/inner.icc"));

        let mut cover = proj.print_setup.inner_paper.clone();
        cover.media_type = String::from("CustomMedia1");
        cover.user_media_id = Some(1);
        cover.icc_profile_path = Some(PathBuf::from("/usr/local/share/color/icc/baryta.icc"));
        proj.print_setup.cover_paper = Some(cover);

        let session = ZineSession::new(proj);
        // Note: dry_run skips ICC file loading if we only test build_cups_request,
        // so test build_cups_request directly for both cover and inner papers.
        let cover_req = session.build_cups_request(
            session.project.print_setup.paper_for_sheet(true),
            String::from("Cover Front"),
            720,
        );
        let inner_req = session.build_cups_request(
            session.project.print_setup.paper_for_sheet(false),
            String::from("Inner Front"),
            720,
        );

        let cover_args = build_lp_command_args(&cover_req, Path::new("/tmp/cover.png")).join(" ");
        let inner_args = build_lp_command_args(&inner_req, Path::new("/tmp/inner.png")).join(" ");

        assert!(cover_args.contains("EpsonColorMode=NoColorAdjustment"));
        assert!(cover_args.contains("cm-calibration=true"));
        assert!(cover_args.contains("UserMediaID=1"));
        assert!(inner_args.contains("UserMediaID=2"));
        assert!(inner_args.contains("MediaType=VelvetFineArt"));
        // With a printer margin: bordered, raster at the render resolution.
        assert!(inner_args.contains("ppi=720"));
    }

    #[test]
    fn papers_take_the_default_printer_and_the_page_size_of_the_sheet() {
        let caps = lumaprint_cups::parse_lpoptions_and_ppd(
            "PageSize/Media Size: Letter *A4 A4.Borderless A3\n\
             MediaType/Media Type: *VelvetFineArt PremiumGlossy\n\
             InputSlot/Paper Source: *Rear FrontFineArt\n\
             Resolution/Resolution: 360dpi *720dpi Max\n",
            None,
        );
        let printer = SystemPrinter {
            queue_name: String::from("Epson_Test"),
            display_name: String::from("Epson Test"),
            device_uri: String::new(),
            is_default: true,
            state_message: String::new(),
            capabilities: caps,
        };
        let geometry = ZineGeometry {
            printer_margin_mm: 0.0,
            ..ZineGeometry::default()
        };
        let mut session =
            ZineSession::new(ZineProject::new("Printer", geometry, 8).expect("valid"));
        session.printers = vec![printer];
        session.adopt_default_printer();
        let paper = session.project.print_setup.inner_paper.clone();
        assert_eq!(paper.queue_name, "Epson_Test");
        assert_eq!(paper.media_type, "VelvetFineArt");
        assert_eq!(paper.resolution, "720dpi");

        // A4 landscape sheet -> PPD page size A4; borderless -> its .Borderless variant.
        let (code, _) = session
            .sheet_page_size(&paper)
            .expect("A4 matches the sheet");
        assert_eq!(code, "A4");
        let req = session.build_cups_request(&paper, String::from("Inner"), 720);
        assert_eq!(req.page_size, "A4.Borderless");
        assert_eq!(
            req.extra_options.get("ppi").map(String::as_str),
            Some("720")
        );
        // A generic driver (no Epson PPD) gets no overcoat option, as in LumaPrint.
        assert_eq!(req.overcoat, None);
    }

    #[test]
    fn borderless_sheets_avoid_the_two_by_two_split_without_a_borderless_page_size() {
        let geometry = ZineGeometry {
            printer_margin_mm: 0.0,
            ..ZineGeometry::default()
        };
        let mut proj = ZineProject::new("Borderless", geometry, 8).expect("valid");
        proj.print_setup.inner_paper.queue_name = String::from("Unknown_Queue");
        let session = ZineSession::new(proj);
        let req = session.build_cups_request(
            session.project.print_setup.paper_for_sheet(false),
            String::from("Inner"),
            720,
        );
        let args = build_lp_command_args(&req, Path::new("/tmp/inner.png")).join(" ");
        assert!(req.borderless);
        // Scaled to the page (`scaling=100`, or `print-scaling=fill` with LumaPrint's borderless
        // fix), never placed at `ppi`.
        assert!(args.contains("scaling="), "{args}");
        assert!(!args.contains("ppi="), "{args}");
    }

    #[test]
    fn all_photos_fit_fill_and_remove_in_one_step() {
        let proj = ZineProject::new("All", ZineGeometry::default(), 8).expect("valid");
        let mut session = ZineSession::new(proj);
        for spread_index in 1..3 {
            session
                .execute(ZineCommand::ApplyPageTemplate {
                    spread_index,
                    side: PageSide::Left,
                    template: BuiltinTemplate::TwoUpVertical,
                })
                .expect("layout");
        }
        let mut placed = Vec::new();
        for (si, spread) in session.project.spreads.iter_mut().enumerate() {
            for slot in &mut spread.image_slots {
                slot.asset_id = Some(lumazine_doc::AssetId(7));
                slot.zoom = 2.0;
                slot.rotation_quarter_turns = 1;
                placed.push((si, slot.id));
            }
        }
        assert!(placed.len() >= 2, "default template has frames");
        session
            .execute(ZineCommand::SetAllPhotosFit(ImageFit::Fill))
            .expect("fill");
        let slots = || session.project.spreads.iter().flat_map(|s| &s.image_slots);
        assert!(slots().all(|s| s.fit == ImageFit::Fill
            && (s.zoom - 1.0).abs() < f32::EPSILON
            && s.rotation_quarter_turns == 1));
        session
            .execute(ZineCommand::RemoveAllPhotosFromFrames)
            .expect("remove");
        assert!(
            session
                .project
                .spreads
                .iter()
                .flat_map(|s| &s.image_slots)
                .all(|s| s.asset_id.is_none())
        );
        session.undo();
        assert!(
            session
                .project
                .spreads
                .iter()
                .flat_map(|s| &s.image_slots)
                .all(|s| s.asset_id.is_some())
        );
    }
}
