//! L1 pure data model for **LumaZine**.
//!
//! Defines the 3-layer geometry model (`sheet_size`, `trim_size`, `bleed_mm`),
//! sheet fit & crop/fold-mark validation, separate cover/inner paper profiles,
//! manual duplex calibration, photo pool assets, grid-snapped image/text slots,
//! and `.lumazine` JSON project persistence.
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

use lumaprint_cms::{RenderingIntent, SoftproofConfig, WorkingColorSpace};
use lumaprint_color::{AbwSettings, Rgb8};
use lumaprint_geom::{AxisAlign, FrameAlign, SizeMm};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Current `.lumazine` JSON schema version.
pub const ZINE_SCHEMA_VERSION: u32 = 1;

/// Default single-page grid columns (`12` per page, `24` per spread).
pub const DEFAULT_PAGE_GRID_COLS: u8 = 12;
/// Default single-page grid rows (`12` per page).
pub const DEFAULT_PAGE_GRID_ROWS: u8 = 12;

/// Document validation and persistence errors.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum DocError {
    #[error("page count {0} must be at least 4 and divisible by 4")]
    InvalidPageCount(usize),
    #[error("invalid geometry: {0}")]
    InvalidGeometry(String),
    #[error("failed to read project '{path}': {reason}")]
    Io { path: String, reason: String },
    #[error("failed to serialize/deserialize project JSON: {0}")]
    Json(String),
    #[error("unsupported project schema version {0} (supported: {ZINE_SCHEMA_VERSION})")]
    UnsupportedSchemaVersion(u32),
    #[error("spread {from} cannot move to position {to} (the cover stays first)")]
    InvalidSpreadMove { from: usize, to: usize },
}

/// Unique identifier for a photo asset in the project's photo pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AssetId(pub u64);

/// Unique identifier for a slot within a spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SlotId(pub u64);

/// Controls how crop and fold marks are drawn on imposed print sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MarkMode {
    /// No marks drawn.
    Off,
    /// Only center fold marks (top and bottom of the spine).
    FoldMarksOnly,
    /// Full outer corner crop marks + center fold marks.
    #[default]
    CropAndFoldMarks,
}

/// Controls whether image frames are allowed to span across the center spine/gutter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GutterRule {
    /// Allowed only on the physical center spread (where both pages lie on one continuous sheet side).
    #[default]
    OnlyCenterSpread,
    /// Allowed on all inner spreads (e.g. for lay-flat or POD workflows).
    AllSpreads,
    /// Never allow frames to cross the gutter.
    Never,
}

/// Manual duplex flip convention when reinserting the paper stack for pass 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DuplexFlip {
    /// Flip along the short edge (standard for landscape booklet sheets fed lengthwise).
    #[default]
    ShortEdge,
    /// Flip along the long edge (rotates back side 180°).
    LongEdge,
}

/// 3-layer geometry model separating physical paper (`sheet_size`), trimmed booklet page (`trim_size`),
/// and optional outer bleed (`bleed_mm`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZineGeometry {
    /// Layer 1: Physical paper sheet loaded in the printer (landscape orientation, e.g. A4 = 297 × 210 mm).
    pub sheet_size: SizeMm,
    /// Layer 2: Final trimmed single-page booklet size (e.g. 140 × 140 mm square or 148 × 210 mm A5).
    /// The open spread is automatically `(2 * trim_size.width_mm) × trim_size.height_mm`.
    pub trim_size: SizeMm,
    /// Layer 3: Bleed allowance outside the trim edges (e.g. `0.0` mm for white-bordered fine art, `3.0` mm for full-bleed trim).
    pub bleed_mm: f64,
    /// Non-printable hardware margin of the printer on each side (`3.0` mm default for standard sheet feed, `0.0` mm for borderless).
    pub printer_margin_mm: f64,
}

impl Default for ZineGeometry {
    fn default() -> Self {
        Self {
            // A4 landscape sheet
            sheet_size: SizeMm {
                width_mm: 297.0,
                height_mm: 210.0,
            },
            // Square 140 × 140 mm zine with generous trim/crop-mark space
            trim_size: SizeMm {
                width_mm: 140.0,
                height_mm: 140.0,
            },
            bleed_mm: 2.0,
            printer_margin_mm: 3.0,
        }
    }
}

/// Live validation report for `ZineGeometry` + mark dimensions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SheetFitReport {
    /// `true` if `(2 * trim_w) <= sheet_w` and `trim_h <= sheet_h`.
    pub fits_on_sheet: bool,
    /// Missing width in mm (`0.0` if it fits).
    pub missing_width_mm: f64,
    /// Missing height in mm (`0.0` if it fits).
    pub missing_height_mm: f64,
    /// Free margin on each horizontal side (left and right of the spread).
    pub free_margin_x_mm: f64,
    /// Free margin on each vertical side (top and bottom of the spread).
    pub free_margin_y_mm: f64,
    /// `true` if full exterior crop marks fit inside the printable area.
    pub crop_marks_fit: bool,
    /// `true` if top/bottom center fold marks fit inside the printable area.
    pub fold_marks_fit: bool,
    /// Recommended mark mode based on available space.
    pub recommended_marks: MarkMode,
}

impl ZineGeometry {
    /// Creates a validated geometry.
    pub fn new(
        sheet_size: SizeMm,
        trim_size: SizeMm,
        bleed_mm: f64,
        printer_margin_mm: f64,
    ) -> Result<Self, DocError> {
        if !sheet_size.width_mm.is_finite()
            || !sheet_size.height_mm.is_finite()
            || sheet_size.width_mm <= 0.0
            || sheet_size.height_mm <= 0.0
        {
            return Err(DocError::InvalidGeometry(String::from(
                "sheet_size must be positive and finite",
            )));
        }
        if !trim_size.width_mm.is_finite()
            || !trim_size.height_mm.is_finite()
            || trim_size.width_mm <= 0.0
            || trim_size.height_mm <= 0.0
        {
            return Err(DocError::InvalidGeometry(String::from(
                "trim_size must be positive and finite",
            )));
        }
        if !bleed_mm.is_finite() || bleed_mm < 0.0 || bleed_mm > 25.0 {
            return Err(DocError::InvalidGeometry(String::from(
                "bleed_mm must be within 0..=25 mm",
            )));
        }
        if !printer_margin_mm.is_finite() || printer_margin_mm < 0.0 || printer_margin_mm > 50.0 {
            return Err(DocError::InvalidGeometry(String::from(
                "printer_margin_mm must be within 0..=50 mm",
            )));
        }
        Ok(Self {
            sheet_size,
            trim_size,
            bleed_mm,
            printer_margin_mm,
        })
    }

    /// Open spread dimensions (`2 * trim_w × trim_h`).
    pub fn spread_size(&self) -> SizeMm {
        SizeMm {
            width_mm: self.trim_size.width_mm * 2.0,
            height_mm: self.trim_size.height_mm,
        }
    }

    /// Evaluates whether the booklet fits on the physical sheet and whether crop/fold marks have room.
    pub fn evaluate_sheet_fit(&self, mark_offset_mm: f64, mark_length_mm: f64) -> SheetFitReport {
        let spread = self.spread_size();
        let diff_w = self.sheet_size.width_mm - spread.width_mm;
        let diff_h = self.sheet_size.height_mm - spread.height_mm;

        let fits_on_sheet = diff_w >= -1e-6 && diff_h >= -1e-6;
        let missing_width_mm = if diff_w < 0.0 { -diff_w } else { 0.0 };
        let missing_height_mm = if diff_h < 0.0 { -diff_h } else { 0.0 };

        let free_margin_x_mm = (diff_w * 0.5).max(0.0);
        let free_margin_y_mm = (diff_h * 0.5).max(0.0);

        let needed_for_mark =
            self.printer_margin_mm.max(0.0) + mark_offset_mm.max(0.0) + mark_length_mm.max(0.0);
        // Crop marks need room outside trim on BOTH axes (or at least enough for the tick outside trim).
        // We check against printable area with a small tolerance so 8.5mm (3mm printer + 2mm gap + 3.5..5mm mark)
        // or exact fit works predictably.
        let crop_marks_fit = fits_on_sheet
            && free_margin_x_mm + 1e-6
                >= (mark_offset_mm + mark_length_mm).max(self.printer_margin_mm)
            && free_margin_y_mm + 1e-6
                >= (mark_offset_mm + mark_length_mm).max(self.printer_margin_mm)
            && free_margin_x_mm + 1e-6
                >= needed_for_mark.min(mark_offset_mm + mark_length_mm + 1.0)
            && free_margin_y_mm + 1e-6
                >= needed_for_mark.min(mark_offset_mm + mark_length_mm + 1.0);

        // Fold marks only sit at top/bottom center (outside trim_h, or tiny 3mm tick inside top/bottom margin).
        let fold_marks_fit = fits_on_sheet
            && (free_margin_y_mm + 1e-6 >= mark_offset_mm + mark_length_mm
                || (free_margin_y_mm + 1e-6 >= 0.0 && free_margin_x_mm >= 0.0));

        let recommended_marks = if !fits_on_sheet {
            MarkMode::Off
        } else if crop_marks_fit {
            MarkMode::CropAndFoldMarks
        } else if fold_marks_fit {
            MarkMode::FoldMarksOnly
        } else {
            MarkMode::Off
        };

        SheetFitReport {
            fits_on_sheet,
            missing_width_mm,
            missing_height_mm,
            free_margin_x_mm,
            free_margin_y_mm,
            crop_marks_fit,
            fold_marks_fit,
            recommended_marks,
        }
    }
}

/// Printer + paper + ICC/ABW color profile configuration (used separately for Cover vs. Inner sheets).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaperProfile {
    /// Human-readable label (e.g. `"Hahnemühle Photo Rag Duo 276"`).
    pub name: String,
    /// CUPS queue name (e.g. `"Epson_SC_P900"`).
    pub queue_name: String,
    /// PPD `PageSize` keyword (e.g. `"A4"`, `"A3"`, `"SuperB"`).
    pub cups_page_size: String,
    /// PPD `MediaType` keyword (e.g. `"VelvetFineArt"`, `"CustomMedia1"`).
    pub media_type: String,
    /// PPD `InputSlot` keyword (e.g. `"RearPaperFeed"`, `"FrontFineArt"`).
    pub input_slot: String,
    /// PPD resolution/quality keyword (e.g. `"720dpi"` or `"SuperFine"`).
    pub resolution: String,
    /// Exact PPD option key (`"Resolution"` or `"PrintQuality"`).
    pub resolution_option_key: String,
    /// Target rasterization DPI sent to CUPS (`360` or `720`).
    pub render_dpi: u32,
    /// Optional Epson SC-P900 Custom Media NVRAM slot (`1..=30`).
    pub user_media_id: Option<u32>,
    /// Optional ICC profile path for 16-bit `liblcms2` transformation.
    pub icc_profile_path: Option<PathBuf>,
    /// ICC rendering intent.
    pub rendering_intent: RenderingIntent,
    /// Black point compensation flag.
    pub black_point_compensation: bool,
    /// Optional Advanced B&W Photo settings (when set, prints monochrome/toned via ABW).
    pub abw: Option<AbwSettings>,
    /// Optional drying time per pass (`0..=255` s) for heavy fine-art papers.
    pub drying_time: Option<u8>,
    /// Detailed printer settings (overcoat, gloss smoothing, bottom edge, panel override).
    #[serde(default)]
    pub detailed: lumaprint_doc::DetailedPrinterSettings,
}

impl PaperProfile {
    /// The paper's printer settings in LumaPrint's model, for the shared printer settings
    /// section (`lumaprint_ui_kit::printer_settings_section`).
    #[must_use]
    pub fn printer_settings(&self) -> lumaprint_doc::PrinterSettings {
        let mut settings = lumaprint_doc::PrinterSettings {
            printer_queue: self.queue_name.clone(),
            media_key: self.media_type.clone(),
            paper_size_key: self.cups_page_size.clone(),
            resolution_key: self.resolution.clone(),
            detailed: self.detailed,
            ..lumaprint_doc::PrinterSettings::default()
        };
        settings.set_input_slot_key(self.input_slot.clone());
        if let Some(quality) =
            lumaprint_doc::PrintQuality::from_cups_resolution_code(&self.resolution)
        {
            settings.quality = quality;
        }
        settings
    }

    /// Takes over the printer settings (queue, media, slot, quality, detailed settings).
    pub fn set_printer_settings(&mut self, settings: &lumaprint_doc::PrinterSettings) {
        self.queue_name.clone_from(&settings.printer_queue);
        self.media_type.clone_from(&settings.media_key);
        self.cups_page_size.clone_from(&settings.paper_size_key);
        self.input_slot.clone_from(&settings.input_slot_key);
        self.resolution.clone_from(&settings.resolution_key);
        self.detailed = settings.detailed;
    }
}

impl Default for PaperProfile {
    fn default() -> Self {
        Self {
            name: String::from("Fine Art Matte Duo"),
            queue_name: String::new(),
            cups_page_size: String::from("A4"),
            media_type: String::from("VelvetFineArt"),
            input_slot: String::from("RearPaperFeed"),
            resolution: String::from("720dpi"),
            resolution_option_key: String::from("Resolution"),
            render_dpi: 720,
            user_media_id: None,
            icc_profile_path: None,
            rendering_intent: RenderingIntent::Perceptual,
            black_point_compensation: true,
            abw: None,
            drying_time: None,
            detailed: lumaprint_doc::DetailedPrinterSettings::default(),
        }
    }
}

/// Measured manual duplex offset of one printer and paper size. Kept in the app settings, not in
/// the project: it belongs to the printer's paper path, so every zine on that printer and paper
/// size uses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplexOffset {
    /// CUPS queue name.
    pub printer: String,
    /// PPD page size code of the sheet (e.g. `A4`), or `<w>x<h>mm` without a matching one.
    pub paper_size: String,
    /// `(dx_mm, dy_mm)` the back sides move by, in the back's reading orientation.
    pub offset_mm: (f64, f64),
}

/// Complete print & manual duplex setup for a zine project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrintSetup {
    /// Optional separate paper/ICC profile for the outer cover sheet (`sheet 0`).
    /// When `None`, `inner_paper` is used for all sheets.
    pub cover_paper: Option<PaperProfile>,
    /// Paper/ICC profile for the inner sheets (and cover if `cover_paper` is `None`).
    pub inner_paper: PaperProfile,
    /// `(dx_mm, dy_mm)` offset applied to **Back** sides during manual duplex. When printing,
    /// the app sets it from the measured [`DuplexOffset`] of the paper's printer and size; the
    /// value stored here is only used where none is known (e.g. in the CLI).
    pub duplex_offset_mm: (f64, f64),
    /// Flip orientation when turning the stack over for pass 2.
    pub duplex_flip: DuplexFlip,
    /// Reverse sheet order on the back pass (depends on printer output tray stacking).
    pub reverse_back_pass_order: bool,
    /// Desired crop/fold mark mode.
    pub mark_mode: MarkMode,
    /// Distance between trim corner and start of crop mark (`2.0` mm default).
    pub crop_mark_offset_mm: f64,
    /// Length of each crop/fold mark line (`5.0` mm default).
    pub crop_mark_length_mm: f64,
    /// Output sharpening strength (`0.0..=1.0`, `0.0` = off).
    pub output_sharpening: f32,
    /// Live softproof configuration for interactive preview.
    pub softproof: SoftproofConfig,
    /// Monitor color space the screen preview is converted to (runtime only, set by the GUI
    /// from Wayland color management; never stored in the project file).
    #[serde(skip)]
    pub display_space: WorkingColorSpace,
}

impl Default for PrintSetup {
    fn default() -> Self {
        Self {
            cover_paper: None,
            inner_paper: PaperProfile::default(),
            duplex_offset_mm: (0.0, 0.0),
            duplex_flip: DuplexFlip::ShortEdge,
            reverse_back_pass_order: false,
            mark_mode: MarkMode::CropAndFoldMarks,
            crop_mark_offset_mm: 2.0,
            crop_mark_length_mm: 5.0,
            output_sharpening: 0.25,
            softproof: SoftproofConfig::default(),
            display_space: WorkingColorSpace::Srgb,
        }
    }
}

impl PrintSetup {
    /// Returns the effective paper profile for a sheet (`cover_paper` for sheet 0 if configured).
    pub fn paper_for_sheet(&self, is_cover_sheet: bool) -> &PaperProfile {
        if is_cover_sheet {
            self.cover_paper.as_ref().unwrap_or(&self.inner_paper)
        } else {
            &self.inner_paper
        }
    }
}

/// Metadata entry for a photo in the project's photo pool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhotoAsset {
    pub id: AssetId,
    pub path: PathBuf,
    pub display_name: String,
    pub width_px: u32,
    pub height_px: u32,
    pub color_space: WorkingColorSpace,
    pub icc_profile_name: String,
}

/// Photo pool holding all imported candidate images for the zine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhotoPool {
    pub next_asset_id: u64,
    pub assets: BTreeMap<AssetId, PhotoAsset>,
}

impl PhotoPool {
    pub fn add_asset(
        &mut self,
        path: PathBuf,
        width_px: u32,
        height_px: u32,
        color_space: WorkingColorSpace,
        icc_profile_name: String,
    ) -> AssetId {
        self.next_asset_id = self.next_asset_id.saturating_add(1).max(1);
        let id = AssetId(self.next_asset_id);
        let display_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("photo_{}", id.0));
        self.assets.insert(
            id,
            PhotoAsset {
                id,
                path,
                display_name,
                width_px,
                height_px,
                color_space,
                icc_profile_name,
            },
        );
        id
    }

    pub fn get(&self, id: AssetId) -> Option<&PhotoAsset> {
        self.assets.get(&id)
    }
}

/// Discrete grid rectangle on a spread (`col` in `0..24`, `row` in `0..12` for default 12×12 per page).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GridRect {
    pub col: u8,
    pub row: u8,
    pub col_span: u8,
    pub row_span: u8,
}

impl GridRect {
    pub const fn new(col: u8, row: u8, col_span: u8, row_span: u8) -> Self {
        Self {
            col,
            row,
            col_span,
            row_span,
        }
    }

    /// Returns `true` if this rectangle crosses the center spine (`page_cols`, typically `12`).
    pub const fn crosses_gutter(self, page_cols: u8) -> bool {
        self.col < page_cols && self.col.saturating_add(self.col_span) > page_cols
    }

    /// Returns `true` if this rectangle lies strictly on the left page (`0..page_cols`).
    pub const fn is_left_page_only(self, page_cols: u8) -> bool {
        self.col.saturating_add(self.col_span) <= page_cols
    }

    /// Returns `true` if this rectangle lies strictly on the right page (`page_cols..2*page_cols`).
    pub const fn is_right_page_only(self, page_cols: u8) -> bool {
        self.col >= page_cols
    }
}

/// Bitmask indicating which trim edges a slot should bleed past (into `bleed_mm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BleedEdges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl BleedEdges {
    pub const NONE: Self = Self {
        left: false,
        right: false,
        top: false,
        bottom: false,
    };

    pub const ALL: Self = Self {
        left: true,
        right: true,
        top: true,
        bottom: true,
    };
}

/// How an image fits inside its frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ImageFit {
    /// Fill the entire frame (crop overflow).
    Fill,
    /// Fit completely inside the frame (letterbox with page background).
    #[default]
    Fit,
}

/// Image slot placed on the parametric spread grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageSlot {
    pub id: SlotId,
    pub grid: GridRect,
    pub asset_id: Option<AssetId>,
    pub fit: ImageFit,
    /// Normalized pan offset (`-1.0..=1.0`, `0.0` = centered).
    pub pan_x: f32,
    /// Normalized pan offset (`-1.0..=1.0`, `0.0` = centered).
    pub pan_y: f32,
    /// Additional zoom factor (`>= 1.0`, `1.0` = default fill/fit).
    pub zoom: f32,
    /// Clockwise 90-degree rotation steps (`0..=3`).
    pub rotation_quarter_turns: u8,
    /// Horizontal mirror flip.
    #[serde(default)]
    pub flip_horizontal: bool,
    /// Vertical mirror flip.
    #[serde(default)]
    pub flip_vertical: bool,
    /// Position of a fitted photo that does not fill the slot (default: centered).
    #[serde(default)]
    pub align: FrameAlign,
    /// Which edges extend into the outer trim bleed.
    pub bleed_edges: BleedEdges,
}

impl ImageSlot {
    pub fn empty(id: SlotId, grid: GridRect) -> Self {
        Self {
            id,
            grid,
            asset_id: None,
            fit: ImageFit::default(),
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
            rotation_quarter_turns: 0,
            flip_horizontal: false,
            flip_vertical: false,
            align: FrameAlign::default(),
            bleed_edges: BleedEdges::NONE,
        }
    }
}

/// Semantic role of a minimalist text slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextSlotRole {
    CoverTitle,
    CoverSubtitle,
    Caption,
    Colophon,
    PageNumber,
}

/// Horizontal text alignment inside a text slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Minimalist template-bound text slot (no multi-page text flow).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSlot {
    pub id: SlotId,
    pub role: TextSlotRole,
    pub grid: GridRect,
    pub text: String,
    pub font_family: String,
    /// Cut of the family: weight (400 regular, 700 bold …), italic, width (5 normal).
    #[serde(default = "text_weight_default")]
    pub font_weight: u16,
    #[serde(default)]
    pub italic: bool,
    #[serde(default = "text_stretch_default")]
    pub font_stretch: u16,
    pub font_size_pt: f32,
    pub align: TextAlign,
    /// Vertical position of the text in its frame (top / middle / bottom).
    #[serde(default = "text_v_align_default")]
    pub v_align: AxisAlign,
    /// The font size follows the frame: the largest size at which the text fits.
    #[serde(default)]
    pub auto_fit: bool,
    pub color: Rgb8,
    /// Line distance as a factor of the font size.
    #[serde(default = "line_spacing_default")]
    pub line_spacing: f32,
    /// Extra space between paragraphs, in lines.
    #[serde(default)]
    pub paragraph_spacing: f32,
    pub visible: bool,
    /// Format style of the box ([`ZineProject::text_styles`]). The box keeps its own complete
    /// format; where it differs from the style, it deviates (*Title +*).
    #[serde(default)]
    pub style: Option<TextStyleId>,
}

fn line_spacing_default() -> f32 {
    1.2
}

fn text_v_align_default() -> AxisAlign {
    AxisAlign::Start
}

fn text_weight_default() -> u16 {
    400
}

fn text_stretch_default() -> u16 {
    5
}

/// Look of a text slot: one style for the whole box.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSlotFormat {
    pub font_family: String,
    #[serde(default = "text_weight_default")]
    pub font_weight: u16,
    #[serde(default)]
    pub italic: bool,
    #[serde(default = "text_stretch_default")]
    pub font_stretch: u16,
    pub font_size_pt: f32,
    pub align: TextAlign,
    #[serde(default = "text_v_align_default")]
    pub v_align: AxisAlign,
    #[serde(default)]
    pub auto_fit: bool,
    pub color: Rgb8,
    #[serde(default = "line_spacing_default")]
    pub line_spacing: f32,
    #[serde(default)]
    pub paragraph_spacing: f32,
}

impl TextSlotFormat {
    /// Starting format of a text slot with `role`.
    #[must_use]
    pub fn for_role(role: TextSlotRole) -> Self {
        let (font_size_pt, align) = match role {
            TextSlotRole::CoverTitle => (22.0, TextAlign::Center),
            TextSlotRole::CoverSubtitle => (12.0, TextAlign::Center),
            TextSlotRole::Caption => (8.5, TextAlign::Left),
            TextSlotRole::Colophon | TextSlotRole::PageNumber => (8.0, TextAlign::Left),
        };
        Self {
            font_family: String::from("Sans"),
            font_weight: 400,
            italic: false,
            font_stretch: 5,
            font_size_pt,
            align,
            v_align: AxisAlign::Start,
            auto_fit: false,
            color: Rgb8::new(30, 30, 30),
            line_spacing: line_spacing_default(),
            paragraph_spacing: 0.0,
        }
    }

    /// Takes over `new` where `self` still has the `old` value: a changed style reaches the
    /// boxes, their own deviations stay.
    fn follow(&mut self, old: &Self, new: &Self) {
        fn field<T: PartialEq + Clone>(value: &mut T, old: &T, new: &T) {
            if value == old {
                *value = new.clone();
            }
        }
        field(&mut self.font_family, &old.font_family, &new.font_family);
        field(&mut self.font_weight, &old.font_weight, &new.font_weight);
        field(&mut self.italic, &old.italic, &new.italic);
        field(&mut self.font_stretch, &old.font_stretch, &new.font_stretch);
        field(&mut self.font_size_pt, &old.font_size_pt, &new.font_size_pt);
        field(&mut self.align, &old.align, &new.align);
        field(&mut self.v_align, &old.v_align, &new.v_align);
        field(&mut self.auto_fit, &old.auto_fit, &new.auto_fit);
        field(&mut self.color, &old.color, &new.color);
        field(&mut self.line_spacing, &old.line_spacing, &new.line_spacing);
        field(
            &mut self.paragraph_spacing,
            &old.paragraph_spacing,
            &new.paragraph_spacing,
        );
    }
}

/// Identifier of a text format style in a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TextStyleId(pub u32);

/// Named text format (*Body text*, *Title*, *Caption* …) shared by text boxes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextFormatStyle {
    pub id: TextStyleId,
    /// Name as the user gave it; the built-in styles keep their English name (translated in
    /// the UI until renamed).
    pub name: String,
    pub format: TextSlotFormat,
}

/// Built-in styles of a new project (and of projects from before styles).
pub const BODY_TEXT_STYLE: TextStyleId = TextStyleId(1);
const ROLE_STYLES: [(u32, &str, TextSlotRole); 4] = [
    (2, "Title", TextSlotRole::CoverTitle),
    (3, "Subtitle", TextSlotRole::CoverSubtitle),
    (4, "Caption", TextSlotRole::Caption),
    (5, "Colophon", TextSlotRole::Colophon),
];

#[must_use]
pub fn default_text_styles() -> Vec<TextFormatStyle> {
    let mut body = TextSlotFormat::for_role(TextSlotRole::Caption);
    body.font_size_pt = 10.0;
    let mut styles = vec![TextFormatStyle {
        id: BODY_TEXT_STYLE,
        name: String::from("Body text"),
        format: body,
    }];
    styles.extend(ROLE_STYLES.iter().map(|(id, name, role)| TextFormatStyle {
        id: TextStyleId(*id),
        name: String::from(*name),
        format: TextSlotFormat::for_role(*role),
    }));
    styles
}

impl TextSlot {
    #[must_use]
    pub fn format(&self) -> TextSlotFormat {
        TextSlotFormat {
            font_family: self.font_family.clone(),
            font_weight: self.font_weight,
            italic: self.italic,
            font_stretch: self.font_stretch,
            font_size_pt: self.font_size_pt,
            align: self.align,
            v_align: self.v_align,
            auto_fit: self.auto_fit,
            color: self.color,
            line_spacing: self.line_spacing,
            paragraph_spacing: self.paragraph_spacing,
        }
    }

    pub fn set_format(&mut self, format: TextSlotFormat) {
        self.font_family = format.font_family;
        self.font_weight = format.font_weight.clamp(1, 1000);
        self.italic = format.italic;
        self.font_stretch = format.font_stretch.clamp(1, 9);
        self.font_size_pt = format.font_size_pt.clamp(1.0, 1000.0);
        self.align = format.align;
        self.v_align = format.v_align;
        self.auto_fit = format.auto_fit;
        self.color = format.color;
        self.line_spacing = format.line_spacing.clamp(0.5, 5.0);
        self.paragraph_spacing = format.paragraph_spacing.clamp(0.0, 10.0);
    }

    pub fn new(id: SlotId, role: TextSlotRole, grid: GridRect, text: impl Into<String>) -> Self {
        let mut slot = Self {
            id,
            role,
            grid,
            text: text.into(),
            font_family: String::new(),
            font_weight: 400,
            italic: false,
            font_stretch: 5,
            font_size_pt: 10.0,
            align: TextAlign::Left,
            v_align: AxisAlign::Start,
            auto_fit: false,
            color: Rgb8::new(30, 30, 30),
            line_spacing: line_spacing_default(),
            paragraph_spacing: 0.0,
            visible: true,
            style: None,
        };
        slot.set_format(TextSlotFormat::for_role(role));
        slot
    }
}

/// Margin & gap parameters for the parametric grid on a spread (in mm).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageMarginsMm {
    pub outer_mm: f64,
    pub inner_gutter_mm: f64,
    pub top_mm: f64,
    pub bottom_mm: f64,
    pub cell_gap_mm: f64,
}

impl Default for PageMarginsMm {
    fn default() -> Self {
        Self {
            outer_mm: 12.0,
            inner_gutter_mm: 10.0,
            top_mm: 12.0,
            bottom_mm: 16.0, // optical bottom weight for fine-art books
            cell_gap_mm: 4.0,
        }
    }
}

/// A logical spread in the zine editor.
///
/// - Spread `0` is the outer cover spread: `[Page N (Back Cover), Page 1 (Front Cover)]`.
/// - Spread `i` (`1..=N/2 - 1`) is the inner spread `[Page 2*i, Page 2*i + 1]`.
/// - Spread `N / 4` is the physical **Center Spread** (both pages sit on the same sheet side).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spread {
    /// 1-based logical page number on the left side (`N` for cover spread).
    pub left_page_number: usize,
    /// 1-based logical page number on the right side (`1` for cover spread).
    pub right_page_number: usize,
    /// Optional template identifier applied to this spread.
    pub template_id: Option<String>,
    /// Page layout last applied to the left / right page (a full-spread layout: both).
    #[serde(default)]
    pub left_layout: Option<String>,
    #[serde(default)]
    pub right_layout: Option<String>,
    /// Per-spread override for margins (falls back to project default margins when `None`).
    pub margins_override: Option<PageMarginsMm>,
    /// Background color of the spread (default paper white).
    pub background_color: Rgb8,
    /// Image frames on this spread.
    pub image_slots: Vec<ImageSlot>,
    /// Optional minimalist text slots on this spread.
    pub text_slots: Vec<TextSlot>,
}

impl Spread {
    pub fn empty(left_page_number: usize, right_page_number: usize) -> Self {
        Self {
            left_page_number,
            right_page_number,
            template_id: None,
            left_layout: None,
            right_layout: None,
            margins_override: None,
            background_color: Rgb8::WHITE,
            image_slots: Vec::new(),
            text_slots: Vec::new(),
        }
    }

    pub fn find_image_slot(&self, id: SlotId) -> Option<&ImageSlot> {
        self.image_slots.iter().find(|s| s.id == id)
    }

    pub fn find_image_slot_mut(&mut self, id: SlotId) -> Option<&mut ImageSlot> {
        self.image_slots.iter_mut().find(|s| s.id == id)
    }

    pub fn find_text_slot(&self, id: SlotId) -> Option<&TextSlot> {
        self.text_slots.iter().find(|s| s.id == id)
    }

    pub fn find_text_slot_mut(&mut self, id: SlotId) -> Option<&mut TextSlot> {
        self.text_slots.iter_mut().find(|s| s.id == id)
    }
}

/// Complete LumaZine project document (persisted as `.lumazine` JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZineProject {
    pub schema_version: u32,
    pub title: String,
    pub author: String,
    /// 3-layer physical & trim geometry.
    pub geometry: ZineGeometry,
    /// Total logical page count (always `>= 4` and divisible by 4).
    pub page_count: usize,
    /// Grid resolution per single page (`cols`, `rows`), default `(12, 12)`.
    pub page_grid_cols: u8,
    pub page_grid_rows: u8,
    /// Default margins for spreads without a per-spread override.
    pub default_margins: PageMarginsMm,
    /// Default image fit mode applied when placing photos into slots or creating new frames.
    #[serde(default)]
    pub default_image_fit: ImageFit,
    /// Gutter-crossing safety rule.
    pub gutter_rule: GutterRule,
    /// Logical spreads (`page_count / 2` entries: index `0` = outer cover `[N, 1]`, index `1..` = inner spreads).
    pub spreads: Vec<Spread>,
    /// Next unique slot identifier.
    pub next_slot_id: u64,
    /// Photo pool with all imported candidate photos.
    pub photo_pool: PhotoPool,
    /// Printer, paper profiles, duplex calibration, and mark settings.
    pub print_setup: PrintSetup,
    /// Text format styles (*Body text*, *Title*, *Caption* …), see [`TextSlot::style`].
    #[serde(default)]
    pub text_styles: Vec<TextFormatStyle>,
}

impl ZineProject {
    /// Creates a new valid zine project with `page_count` pages (must be `>= 4` and divisible by 4).
    pub fn new(
        title: impl Into<String>,
        geometry: ZineGeometry,
        page_count: usize,
    ) -> Result<Self, DocError> {
        if page_count < 4 || !page_count.is_multiple_of(4) {
            return Err(DocError::InvalidPageCount(page_count));
        }
        let spreads = build_spread_skeleton(page_count);
        Ok(Self {
            schema_version: ZINE_SCHEMA_VERSION,
            title: title.into(),
            author: String::new(),
            geometry,
            page_count,
            page_grid_cols: DEFAULT_PAGE_GRID_COLS,
            page_grid_rows: DEFAULT_PAGE_GRID_ROWS,
            default_margins: PageMarginsMm::default(),
            default_image_fit: ImageFit::default(),
            gutter_rule: GutterRule::OnlyCenterSpread,
            spreads,
            next_slot_id: 1,
            photo_pool: PhotoPool::default(),
            print_setup: PrintSetup::default(),
            text_styles: default_text_styles(),
        })
    }

    #[must_use]
    pub fn text_style(&self, id: TextStyleId) -> Option<&TextFormatStyle> {
        self.text_styles.iter().find(|s| s.id == id)
    }

    /// Style for text slots without one: by role, otherwise *Body text* (or the first style).
    fn style_for_role(&self, role: TextSlotRole) -> Option<TextStyleId> {
        let by_role = ROLE_STYLES
            .iter()
            .find(|(_, _, r)| *r == role)
            .map(|(id, _, _)| TextStyleId(*id));
        [by_role, Some(BODY_TEXT_STYLE)]
            .into_iter()
            .flatten()
            .find(|id| self.text_style(*id).is_some())
            .or_else(|| self.text_styles.first().map(|s| s.id))
    }

    /// Gives every text slot a style. Projects from before styles get the built-in ones; their
    /// boxes keep their look (`apply_format == false`), new boxes from templates take the
    /// style's format.
    pub fn link_text_styles(&mut self, apply_format: bool) {
        if self.text_styles.is_empty() {
            self.text_styles = default_text_styles();
        }
        let styles = self.text_styles.clone();
        let roles: Vec<(TextSlotRole, Option<TextStyleId>)> = [
            TextSlotRole::CoverTitle,
            TextSlotRole::CoverSubtitle,
            TextSlotRole::Caption,
            TextSlotRole::Colophon,
            TextSlotRole::PageNumber,
        ]
        .into_iter()
        .map(|r| (r, self.style_for_role(r)))
        .collect();
        for slot in self
            .spreads
            .iter_mut()
            .flat_map(|s| s.text_slots.iter_mut())
        {
            if slot
                .style
                .is_some_and(|id| styles.iter().any(|s| s.id == id))
            {
                continue;
            }
            slot.style = roles
                .iter()
                .find(|(r, _)| *r == slot.role)
                .and_then(|(_, id)| *id);
            if apply_format
                && let Some(style) = slot.style.and_then(|id| styles.iter().find(|s| s.id == id))
            {
                slot.set_format(style.format.clone());
            }
        }
    }

    /// Whether `slot` differs from its style (shown as *Title +*).
    #[must_use]
    pub fn text_slot_deviates(&self, slot: &TextSlot) -> bool {
        slot.style
            .and_then(|id| self.text_style(id))
            .is_some_and(|s| s.format != slot.format())
    }

    /// Changes the format of style `id`; the boxes of the style follow except where they
    /// deviate.
    pub fn update_text_style(&mut self, id: TextStyleId, format: TextSlotFormat) {
        let mut probe = TextSlot::new(
            SlotId(0),
            TextSlotRole::Caption,
            GridRect::new(0, 0, 1, 1),
            "",
        );
        probe.set_format(format);
        let new = probe.format();
        let Some(style) = self.text_styles.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let old = std::mem::replace(&mut style.format, new.clone());
        for slot in self
            .spreads
            .iter_mut()
            .flat_map(|s| s.text_slots.iter_mut())
            .filter(|t| t.style == Some(id))
        {
            let mut format = slot.format();
            format.follow(&old, &new);
            slot.set_format(format);
        }
    }

    /// Adds a style and returns its id.
    pub fn add_text_style(&mut self, name: String, format: TextSlotFormat) -> TextStyleId {
        let id = TextStyleId(self.text_styles.iter().map(|s| s.id.0).max().unwrap_or(0) + 1);
        self.text_styles.push(TextFormatStyle { id, name, format });
        id
    }

    /// Removes style `id` (not the last one); its boxes keep their look and get *Body text* (or
    /// the first remaining style).
    pub fn remove_text_style(&mut self, id: TextStyleId) {
        if self.text_styles.len() < 2 {
            return;
        }
        self.text_styles.retain(|s| s.id != id);
        let fallback = Some(BODY_TEXT_STYLE)
            .filter(|b| self.text_style(*b).is_some())
            .or_else(|| self.text_styles.first().map(|s| s.id));
        for slot in self
            .spreads
            .iter_mut()
            .flat_map(|s| s.text_slots.iter_mut())
            .filter(|t| t.style == Some(id))
        {
            slot.style = fallback;
        }
    }

    /// Allocates a new unique `SlotId`.
    pub fn alloc_slot_id(&mut self) -> SlotId {
        let id = SlotId(self.next_slot_id.max(1));
        self.next_slot_id = id.0.saturating_add(1);
        id
    }

    /// Index of the physical center spread (`page_count / 4`).
    /// For 8 pages -> spread 2 `(4, 5)`; for 12 pages -> spread 3 `(6, 7)`.
    pub const fn center_spread_index(&self) -> usize {
        self.page_count / 4
    }

    /// Returns `true` if `spread_index` is the outer cover spread (`0`).
    pub const fn is_cover_spread(&self, spread_index: usize) -> bool {
        spread_index == 0
    }

    /// Returns `true` if `spread_index` is the physical center spread.
    pub const fn is_center_spread(&self, spread_index: usize) -> bool {
        spread_index == self.center_spread_index()
    }

    /// Returns the effective margins for `spread_index`.
    pub fn effective_margins(&self, spread_index: usize) -> PageMarginsMm {
        self.spreads
            .get(spread_index)
            .and_then(|s| s.margins_override)
            .unwrap_or(self.default_margins)
    }

    /// Evaluates the 3-layer geometry against the current mark settings.
    pub fn sheet_fit_report(&self) -> SheetFitReport {
        self.geometry.evaluate_sheet_fit(
            self.print_setup.crop_mark_offset_mm,
            self.print_setup.crop_mark_length_mm,
        )
    }

    /// Counts how many image slots across the entire zine reference each `AssetId`.
    pub fn photo_usage_counts(&self) -> BTreeMap<AssetId, usize> {
        let mut counts = BTreeMap::new();
        for spread in &self.spreads {
            for slot in &spread.image_slots {
                if let Some(asset_id) = slot.asset_id {
                    *counts.entry(asset_id).or_insert(0) += 1;
                }
            }
        }
        counts
    }

    /// Adds 4 pages (2 new inner spreads) inserted right before the back cover while preserving
    /// all existing cover and inner spread layouts, then updates logical page numbers.
    pub fn add_four_pages(&mut self) {
        let insert_at = self.spreads.len();
        self.spreads.insert(insert_at, Spread::empty(0, 0));
        self.spreads.insert(insert_at + 1, Spread::empty(0, 0));
        self.page_count += 4;
        self.renumber_spreads();
    }

    /// Removes the last 4 inner pages (2 spreads) if `page_count >= 8`, preserving the cover spread.
    pub fn remove_four_pages(&mut self) -> Result<(), DocError> {
        if self.page_count < 8 {
            return Err(DocError::InvalidPageCount(
                self.page_count.saturating_sub(4),
            ));
        }
        self.spreads.pop();
        self.spreads.pop();
        self.page_count -= 4;
        self.renumber_spreads();
        Ok(())
    }

    /// Moves inner spread `from` to position `to` (both `1..spreads.len()`); the spreads in
    /// between shift by one and all page numbers follow. The cover spread (`0`) stays first.
    pub fn move_spread(&mut self, from: usize, to: usize) -> Result<(), DocError> {
        let len = self.spreads.len();
        if from == 0 || to == 0 || from >= len || to >= len {
            return Err(DocError::InvalidSpreadMove { from, to });
        }
        let spread = self.spreads.remove(from);
        self.spreads.insert(to, spread);
        self.renumber_spreads();
        Ok(())
    }

    /// Recomputes `left_page_number` and `right_page_number` for all spreads from `page_count`.
    pub fn renumber_spreads(&mut self) {
        let n = self.page_count;
        if let Some(cover) = self.spreads.first_mut() {
            cover.left_page_number = n;
            cover.right_page_number = 1;
        }
        for (i, spread) in self.spreads.iter_mut().enumerate().skip(1) {
            spread.left_page_number = 2 * i;
            spread.right_page_number = 2 * i + 1;
        }
    }

    /// Finds the spread index and side (`is_right`) for a 1-based logical page number (`1..=page_count`).
    pub fn locate_page(&self, page_number: usize) -> Option<(usize, bool)> {
        if page_number == 0 || page_number > self.page_count {
            return None;
        }
        if page_number == 1 {
            return Some((0, true));
        }
        if page_number == self.page_count {
            return Some((0, false));
        }
        let spread_idx = page_number / 2;
        let is_right = page_number % 2 == 1;
        Some((spread_idx, is_right))
    }

    /// Saves the project to a `.lumazine` JSON file.
    pub fn save_to_file(&self, path: impl AsRef<Path>) -> Result<(), DocError> {
        let json = serde_json::to_string_pretty(self).map_err(|e| DocError::Json(e.to_string()))?;
        let p = path.as_ref();
        std::fs::write(p, json).map_err(|e| DocError::Io {
            path: p.display().to_string(),
            reason: e.to_string(),
        })
    }

    /// Loads a project from a `.lumazine` JSON file.
    pub fn load_from_file(path: impl AsRef<Path>) -> Result<Self, DocError> {
        let p = path.as_ref();
        let raw = std::fs::read_to_string(p).map_err(|e| DocError::Io {
            path: p.display().to_string(),
            reason: e.to_string(),
        })?;
        let mut project: Self =
            serde_json::from_str(&raw).map_err(|e| DocError::Json(e.to_string()))?;
        if project.schema_version != ZINE_SCHEMA_VERSION {
            return Err(DocError::UnsupportedSchemaVersion(project.schema_version));
        }
        if project.page_count < 4 || !project.page_count.is_multiple_of(4) {
            return Err(DocError::InvalidPageCount(project.page_count));
        }
        project.link_text_styles(false);
        Ok(project)
    }
}

fn build_spread_skeleton(page_count: usize) -> Vec<Spread> {
    let mut spreads = Vec::with_capacity(page_count / 2);
    // Spread 0: Outer Cover [Back Cover (N), Front Cover (1)]
    spreads.push(Spread::empty(page_count, 1));
    // Inner spreads: (2, 3), (4, 5), ..., (N-2, N-1)
    let inner_count = page_count / 2 - 1;
    for i in 1..=inner_count {
        spreads.push(Spread::empty(2 * i, 2 * i + 1));
    }
    spreads
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_formats_from_before_spacing_load_with_normal_spacing_and_styles_pass_it_on() {
        let mut format = serde_json::to_value(TextSlotFormat::for_role(TextSlotRole::Caption))
            .expect("serializes");
        if let Some(map) = format.as_object_mut() {
            map.remove("line_spacing");
            map.remove("paragraph_spacing");
        }
        let old: TextSlotFormat = serde_json::from_value(format).expect("old format loads");
        assert!((old.line_spacing - 1.2).abs() < 1e-6);
        assert!(old.paragraph_spacing.abs() < 1e-6);

        // A box that follows its style takes a new spacing; one with its own keeps it.
        let mut follows = old.clone();
        let mut own = TextSlotFormat {
            paragraph_spacing: 1.0,
            ..old.clone()
        };
        let new = TextSlotFormat {
            line_spacing: 1.5,
            paragraph_spacing: 0.5,
            ..old.clone()
        };
        follows.follow(&old, &new);
        own.follow(&old, &new);
        assert_eq!(follows, new);
        assert!((own.line_spacing - 1.5).abs() < 1e-6);
        assert!((own.paragraph_spacing - 1.0).abs() < 1e-6);
    }

    #[test]
    fn square_140_on_a4_landscape_fits_with_crop_and_fold_marks() {
        let geom = ZineGeometry::new(
            SizeMm {
                width_mm: 297.0,
                height_mm: 210.0,
            },
            SizeMm {
                width_mm: 140.0,
                height_mm: 140.0,
            },
            2.0,
            3.0,
        )
        .expect("valid geometry");

        let report = geom.evaluate_sheet_fit(2.0, 5.0);
        assert!(report.fits_on_sheet);
        assert!((report.free_margin_x_mm - 8.5).abs() < 1e-6);
        assert!((report.free_margin_y_mm - 35.0).abs() < 1e-6);
        assert!(report.crop_marks_fit);
        assert!(report.fold_marks_fit);
        assert_eq!(report.recommended_marks, MarkMode::CropAndFoldMarks);
    }

    #[test]
    fn a4_booklet_on_a3_landscape_disables_crop_marks_keeps_fold_marks() {
        let geom = ZineGeometry::new(
            SizeMm {
                width_mm: 420.0,
                height_mm: 297.0,
            },
            SizeMm {
                width_mm: 210.0,
                height_mm: 297.0,
            },
            0.0,
            3.0,
        )
        .expect("valid geometry");

        let report = geom.evaluate_sheet_fit(2.0, 5.0);
        assert!(report.fits_on_sheet);
        assert!(!report.crop_marks_fit);
        assert!(report.fold_marks_fit);
        assert_eq!(report.recommended_marks, MarkMode::FoldMarksOnly);
    }

    #[test]
    fn oversized_trim_reports_missing_mm() {
        let geom = ZineGeometry::new(
            SizeMm {
                width_mm: 420.0,
                height_mm: 297.0,
            },
            SizeMm {
                width_mm: 220.0,
                height_mm: 300.0,
            },
            0.0,
            3.0,
        )
        .expect("valid geometry");

        let report = geom.evaluate_sheet_fit(2.0, 5.0);
        assert!(!report.fits_on_sheet);
        assert!((report.missing_width_mm - 20.0).abs() < 1e-6);
        assert!((report.missing_height_mm - 3.0).abs() < 1e-6);
        assert_eq!(report.recommended_marks, MarkMode::Off);
    }

    #[test]
    fn project_enforces_multiples_of_four_and_locates_pages() {
        assert!(ZineProject::new("Bad", ZineGeometry::default(), 6).is_err());
        assert!(ZineProject::new("Bad", ZineGeometry::default(), 2).is_err());

        let mut proj = ZineProject::new("Test Zine", ZineGeometry::default(), 12).expect("valid");
        assert_eq!(proj.spreads.len(), 6);
        assert_eq!(proj.center_spread_index(), 3);
        assert_eq!(proj.spreads[0].left_page_number, 12);
        assert_eq!(proj.spreads[0].right_page_number, 1);
        assert_eq!(proj.spreads[3].left_page_number, 6);
        assert_eq!(proj.spreads[3].right_page_number, 7);

        assert_eq!(proj.locate_page(1), Some((0, true)));
        assert_eq!(proj.locate_page(12), Some((0, false)));
        assert_eq!(proj.locate_page(6), Some((3, false)));
        assert_eq!(proj.locate_page(7), Some((3, true)));

        proj.add_four_pages();
        assert_eq!(proj.page_count, 16);
        assert_eq!(proj.spreads.len(), 8);
        assert_eq!(proj.spreads[0].left_page_number, 16);
        assert_eq!(proj.center_spread_index(), 4);

        proj.remove_four_pages().expect("remove 4");
        assert_eq!(proj.page_count, 12);
        assert_eq!(proj.spreads[0].left_page_number, 12);
    }

    #[test]
    fn moving_a_spread_keeps_the_cover_and_renumbers() {
        let mut proj = ZineProject::new("Move", ZineGeometry::default(), 12).expect("project");
        for (i, spread) in proj.spreads.iter_mut().enumerate() {
            spread.template_id = Some(format!("s{i}"));
        }
        proj.move_spread(1, 4).expect("move");
        let order: Vec<_> = proj
            .spreads
            .iter()
            .map(|s| s.template_id.clone().unwrap_or_default())
            .collect();
        assert_eq!(order, ["s0", "s2", "s3", "s4", "s1", "s5"]);
        assert_eq!(proj.spreads[4].left_page_number, 8);
        assert_eq!(proj.spreads[4].right_page_number, 9);
        assert_eq!(proj.spreads[1].left_page_number, 2);
        assert!(proj.move_spread(0, 2).is_err());
        assert!(proj.move_spread(2, 0).is_err());
        assert!(proj.move_spread(2, 6).is_err());
    }

    #[test]
    fn json_roundtrip_persistence() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("demo.lumazine");
        let mut proj = ZineProject::new("Nordsee", ZineGeometry::default(), 8).expect("valid");
        let asset_id = proj.photo_pool.add_asset(
            PathBuf::from("/photos/img01.tif"),
            4000,
            3000,
            WorkingColorSpace::AdobeRgb1998,
            String::from("Adobe RGB (1998)"),
        );
        let slot_id = proj.alloc_slot_id();
        let mut slot = ImageSlot::empty(slot_id, GridRect::new(12, 0, 12, 12));
        slot.asset_id = Some(asset_id);
        proj.spreads[0].image_slots.push(slot);

        proj.save_to_file(&path).expect("save");
        let loaded = ZineProject::load_from_file(&path).expect("load");
        assert_eq!(proj, loaded);
        assert_eq!(loaded.photo_usage_counts().get(&asset_id), Some(&1));
    }

    fn project_with_two_captions() -> (ZineProject, SlotId, SlotId) {
        let mut p = ZineProject::new("Styles", ZineGeometry::default(), 8).expect("project");
        let a = TextSlot::new(
            SlotId(901),
            TextSlotRole::Caption,
            GridRect::new(0, 0, 2, 1),
            "a",
        );
        let b = TextSlot::new(
            SlotId(902),
            TextSlotRole::Caption,
            GridRect::new(2, 0, 2, 1),
            "b",
        );
        p.spreads[1].text_slots.extend([a, b]);
        p.link_text_styles(true);
        (p, SlotId(901), SlotId(902))
    }

    #[test]
    fn style_changes_reach_boxes_except_their_deviations() {
        let (mut p, a, b) = project_with_two_captions();
        let caption = p.spreads[1]
            .find_text_slot(a)
            .and_then(|t| t.style)
            .expect("style");
        assert_eq!(
            p.text_style(caption).map(|s| s.name.as_str()),
            Some("Caption")
        );

        // Box b deviates in color.
        if let Some(t) = p.spreads[1].find_text_slot_mut(b) {
            t.color = Rgb8::new(200, 0, 0);
        }
        let b_slot = p.spreads[1].find_text_slot(b).cloned().expect("b");
        assert!(p.text_slot_deviates(&b_slot));

        let mut format = p
            .text_style(caption)
            .map(|s| s.format.clone())
            .expect("format");
        format.font_size_pt = 11.0;
        format.color = Rgb8::new(0, 0, 90);
        p.update_text_style(caption, format);

        let a_slot = p.spreads[1].find_text_slot(a).cloned().expect("a");
        let b_slot = p.spreads[1].find_text_slot(b).cloned().expect("b");
        assert_eq!(
            (a_slot.font_size_pt, a_slot.color),
            (11.0, Rgb8::new(0, 0, 90))
        );
        assert_eq!(
            (b_slot.font_size_pt, b_slot.color),
            (11.0, Rgb8::new(200, 0, 0))
        );
        assert!(!p.text_slot_deviates(&a_slot));
        assert!(p.text_slot_deviates(&b_slot));
    }

    #[test]
    fn projects_without_styles_keep_their_look() {
        let (mut p, a, _) = project_with_two_captions();
        if let Some(t) = p.spreads[1].find_text_slot_mut(a) {
            t.font_size_pt = 14.0;
        }
        p.text_styles.clear();
        for t in p.spreads.iter_mut().flat_map(|s| s.text_slots.iter_mut()) {
            t.style = None;
        }
        p.link_text_styles(false);
        assert_eq!(p.text_styles.len(), default_text_styles().len());
        let slot = p.spreads[1].find_text_slot(a).cloned().expect("a");
        assert_eq!(slot.font_size_pt, 14.0);
        assert!(slot.style.is_some());
        assert!(p.text_slot_deviates(&slot));
    }

    #[test]
    fn removing_a_style_keeps_the_boxes() {
        let (mut p, a, _) = project_with_two_captions();
        let caption = p.spreads[1]
            .find_text_slot(a)
            .and_then(|t| t.style)
            .expect("style");
        let before = p.spreads[1].find_text_slot(a).map(TextSlot::format);
        p.remove_text_style(caption);
        let slot = p.spreads[1].find_text_slot(a).cloned().expect("a");
        assert_eq!(slot.style, Some(BODY_TEXT_STYLE));
        assert_eq!(Some(slot.format()), before);
        // The last style stays.
        while p.text_styles.len() > 1 {
            let id = p.text_styles[0].id;
            p.remove_text_style(id);
        }
        let last = p.text_styles[0].id;
        p.remove_text_style(last);
        assert_eq!(p.text_styles.len(), 1);
    }
}
