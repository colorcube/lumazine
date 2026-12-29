//! L2 Parametric Grid Solver, Curated Template Library, and Gutter Safety Rules (`lumazine-grid`).
//!
//! Enforces the anti-feature-creep design rule: every image and text slot snaps to a discrete
//! `page_grid_cols × page_grid_rows` (default `12 × 12` per page, `24 × 12` per spread) grid,
//! projected cleanly into physical millimeters relative to `trim_size`.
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

use lumaprint_geom::RectMm;
use lumazine_doc::{
    BleedEdges, GridRect, GutterRule, ImageSlot, PageMarginsMm, SlotId, Spread, TextSlot,
    TextSlotRole, ZineGeometry, ZineProject,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Grid & template errors.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GridError {
    #[error(
        "grid rectangle ({col},{row} +{col_span}x{row_span}) is out of bounds for {max_cols}x{max_rows}"
    )]
    OutOfBounds {
        col: u8,
        row: u8,
        col_span: u8,
        row_span: u8,
        max_cols: u8,
        max_rows: u8,
    },
    #[error("gutter crossing is not allowed on spread {spread_index} under rule {rule:?}")]
    GutterCrossingForbidden {
        spread_index: usize,
        rule: GutterRule,
    },
    #[error("unknown template id '{0}'")]
    UnknownTemplate(String),
    #[error("slot {0:?} not found on spread")]
    SlotNotFound(SlotId),
}

/// Side of a spread when applying single-page templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageSide {
    Left,
    Right,
}

/// Gutter validation diagnostic for a spread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GutterWarning {
    pub spread_index: usize,
    pub slot_id: SlotId,
    pub is_center_spread: bool,
}

/// Physical rectangle of a solved slot on a spread (`0..2*trim_w × 0..trim_h`),
/// with optional bleed expansion past the outer trim edges.
#[derive(Debug, Clone, PartialEq)]
pub struct SolvedSlotRect {
    pub slot_id: SlotId,
    /// Visual rectangle in spread coordinates (may extend into negative coordinates or beyond `spread_w/h` when bleeding).
    pub rect_mm: RectMm,
    /// `true` if the slot crosses the center spine (`x = trim_w`).
    pub crosses_gutter: bool,
}

/// Solved physical layout for a single logical spread.
#[derive(Debug, Clone, PartialEq)]
pub struct SolvedSpreadLayout {
    pub spread_index: usize,
    pub spread_width_mm: f64,
    pub spread_height_mm: f64,
    pub image_rects: Vec<SolvedSlotRect>,
    pub text_rects: Vec<SolvedSlotRect>,
    pub gutter_warnings: Vec<GutterWarning>,
}

/// Validates that `rect` fits inside `spread_cols × page_rows` with non-zero spans.
pub fn validate_grid_rect(rect: GridRect, page_cols: u8, page_rows: u8) -> Result<(), GridError> {
    let max_cols = page_cols.saturating_mul(2);
    if rect.col_span == 0
        || rect.row_span == 0
        || rect.col.saturating_add(rect.col_span) > max_cols
        || rect.row.saturating_add(rect.row_span) > page_rows
    {
        return Err(GridError::OutOfBounds {
            col: rect.col,
            row: rect.row,
            col_span: rect.col_span,
            row_span: rect.row_span,
            max_cols,
            max_rows: page_rows,
        });
    }
    Ok(())
}

/// Returns `true` if crossing the spine is permitted on `spread_index` under `project.gutter_rule`.
pub fn is_gutter_crossing_allowed(project: &ZineProject, spread_index: usize) -> bool {
    match project.gutter_rule {
        GutterRule::AllSpreads => !project.is_cover_spread(spread_index),
        GutterRule::OnlyCenterSpread => project.is_center_spread(spread_index),
        GutterRule::Never => false,
    }
}

/// Projects a discrete `GridRect` into physical spread coordinates (`mm`),
/// applying page margins, cell gaps, and optional outer bleed expansion.
pub fn project_grid_rect_mm(
    rect: GridRect,
    bleed_edges: BleedEdges,
    geom: &ZineGeometry,
    margins: PageMarginsMm,
    page_cols: u8,
    page_rows: u8,
) -> RectMm {
    let trim_w = geom.trim_size.width_mm;
    let trim_h = geom.trim_size.height_mm;
    let spread_w = trim_w * 2.0;
    let cols_u = page_cols.max(1);
    let rows_u = page_rows.max(1);
    let cols_f = f64::from(cols_u);
    let rows_f = f64::from(rows_u);
    let raw_gap = margins.cell_gap_mm.max(0.0);

    // Compute horizontal coordinates on left page (0..page_cols) and right page (page_cols..2*page_cols).
    // Proper Swiss/InDesign modular grid: all N cells have identical width/height and (N-1) equal gutters!
    let left_area_x0 = margins.outer_mm;
    let right_area_x0 = trim_w + margins.inner_gutter_mm;
    let area_w = (trim_w - margins.outer_mm - margins.inner_gutter_mm).max(1.0);
    let max_gap_x = if cols_u > 1 {
        ((area_w - cols_f * 0.5) / f64::from(cols_u - 1)).max(0.0)
    } else {
        0.0
    };
    let gap_x = raw_gap.min(max_gap_x);
    let cell_w = ((area_w - f64::from(cols_u.saturating_sub(1)) * gap_x) / cols_f).max(0.5);

    let area_y0 = margins.top_mm;
    let area_h = (trim_h - margins.top_mm - margins.bottom_mm).max(1.0);
    let max_gap_y = if rows_u > 1 {
        ((area_h - rows_f * 0.5) / f64::from(rows_u - 1)).max(0.0)
    } else {
        0.0
    };
    let gap_y = raw_gap.min(max_gap_y);
    let cell_h = ((area_h - f64::from(rows_u.saturating_sub(1)) * gap_y) / rows_f).max(0.5);

    let col_start = rect.col;
    let col_end = rect.col.saturating_add(rect.col_span);
    let row_start = rect.row;
    let row_end = rect.row.saturating_add(rect.row_span);

    let col_x_start = |c: u8| -> f64 {
        if c < cols_u {
            left_area_x0 + f64::from(c) * (cell_w + gap_x)
        } else {
            let rc = c.saturating_sub(cols_u);
            right_area_x0 + f64::from(rc) * (cell_w + gap_x)
        }
    };

    let col_x_end = |c_end: u8| -> f64 {
        if c_end <= cols_u {
            let n = c_end.max(1);
            left_area_x0 + f64::from(n) * cell_w + f64::from(n.saturating_sub(1)) * gap_x
        } else {
            let rc = c_end.saturating_sub(cols_u).max(1);
            right_area_x0 + f64::from(rc) * cell_w + f64::from(rc.saturating_sub(1)) * gap_x
        }
    };

    let mut x0 = col_x_start(col_start);
    let mut x1 = col_x_end(col_end);

    let mut y0 = area_y0 + f64::from(row_start) * (cell_h + gap_y);
    let row_end_n = row_end.max(1);
    let mut y1 =
        area_y0 + f64::from(row_end_n) * cell_h + f64::from(row_end_n.saturating_sub(1)) * gap_y;

    // Apply bleed expansion on edges explicitly marked for full-bleed.
    let bleed = geom.bleed_mm.max(0.0);
    if bleed_edges.left && col_start == 0 {
        x0 = -bleed;
    } else if bleed_edges.left && col_start == page_cols {
        // Right page touching the spine: extend to spine (x = trim_w) without bleeding into left page.
        x0 = trim_w;
    }
    if bleed_edges.right && col_end == page_cols.saturating_mul(2) {
        x1 = spread_w + bleed;
    } else if bleed_edges.right && col_end == page_cols {
        // Left page touching the spine: extend cleanly to spine (x = trim_w).
        x1 = trim_w;
    }
    if bleed_edges.top && row_start == 0 {
        y0 = -bleed;
    }
    if bleed_edges.bottom && row_end == page_rows {
        y1 = trim_h + bleed;
    }

    RectMm {
        x_mm: x0,
        y_mm: y0,
        width_mm: (x1 - x0).max(0.5),
        height_mm: (y1 - y0).max(0.5),
    }
}

/// Solves all image and text slots on `spread_index` into physical millimeter coordinates
/// and collects any gutter-crossing warnings.
pub fn solve_spread_layout(
    project: &ZineProject,
    spread_index: usize,
) -> Option<SolvedSpreadLayout> {
    let spread = project.spreads.get(spread_index)?;
    let margins = project.effective_margins(spread_index);
    let spread_sz = project.geometry.spread_size();
    let allow_gutter = is_gutter_crossing_allowed(project, spread_index);
    let is_center = project.is_center_spread(spread_index);

    let mut image_rects = Vec::with_capacity(spread.image_slots.len());
    let mut gutter_warnings = Vec::new();

    for slot in &spread.image_slots {
        let crosses = slot.grid.crosses_gutter(project.page_grid_cols);
        if crosses && !allow_gutter {
            gutter_warnings.push(GutterWarning {
                spread_index,
                slot_id: slot.id,
                is_center_spread: is_center,
            });
        }
        let rect_mm = project_grid_rect_mm(
            slot.grid,
            slot.bleed_edges,
            &project.geometry,
            margins,
            project.page_grid_cols,
            project.page_grid_rows,
        );
        image_rects.push(SolvedSlotRect {
            slot_id: slot.id,
            rect_mm,
            crosses_gutter: crosses,
        });
    }

    let mut text_rects = Vec::with_capacity(spread.text_slots.len());
    // Hidden text slots are laid out too (the editor shows them faintly); the renderers skip
    // them in print.
    for tslot in &spread.text_slots {
        let crosses = tslot.grid.crosses_gutter(project.page_grid_cols);
        let rect_mm = project_grid_rect_mm(
            tslot.grid,
            BleedEdges::NONE,
            &project.geometry,
            margins,
            project.page_grid_cols,
            project.page_grid_rows,
        );
        text_rects.push(SolvedSlotRect {
            slot_id: tslot.id,
            rect_mm,
            crosses_gutter: crosses,
        });
    }

    Some(SolvedSpreadLayout {
        spread_index,
        spread_width_mm: spread_sz.width_mm,
        spread_height_mm: spread_sz.height_mm,
        image_rects,
        text_rects,
        gutter_warnings,
    })
}

/// Validates a grid resize/move operation on an existing slot and applies it if legal.
pub fn resize_image_slot_on_grid(
    project: &mut ZineProject,
    spread_index: usize,
    slot_id: SlotId,
    new_grid: GridRect,
) -> Result<(), GridError> {
    validate_grid_rect(new_grid, project.page_grid_cols, project.page_grid_rows)?;
    if new_grid.crosses_gutter(project.page_grid_cols)
        && !is_gutter_crossing_allowed(project, spread_index)
    {
        return Err(GridError::GutterCrossingForbidden {
            spread_index,
            rule: project.gutter_rule,
        });
    }
    let spread = project
        .spreads
        .get_mut(spread_index)
        .ok_or(GridError::SlotNotFound(slot_id))?;
    let slot = spread
        .find_image_slot_mut(slot_id)
        .ok_or(GridError::SlotNotFound(slot_id))?;
    slot.grid = new_grid;
    Ok(())
}

/// Validates a grid resize/move operation on an existing text slot and applies it if legal.
pub fn resize_text_slot_on_grid(
    project: &mut ZineProject,
    spread_index: usize,
    slot_id: SlotId,
    new_grid: GridRect,
) -> Result<(), GridError> {
    validate_grid_rect(new_grid, project.page_grid_cols, project.page_grid_rows)?;
    let spread = project
        .spreads
        .get_mut(spread_index)
        .ok_or(GridError::SlotNotFound(slot_id))?;
    let slot = spread
        .find_text_slot_mut(slot_id)
        .ok_or(GridError::SlotNotFound(slot_id))?;
    slot.grid = new_grid;
    Ok(())
}

/// Maps a physical spread coordinate `(x_mm, y_mm)` to the nearest discrete grid cell `(col, row)`
/// within `0..2*page_cols` and `0..page_rows`.
pub fn snap_point_mm_to_grid_cell(
    x_mm: f64,
    y_mm: f64,
    geom: &ZineGeometry,
    margins: PageMarginsMm,
    page_cols: u8,
    page_rows: u8,
) -> (u8, u8) {
    let trim_w = geom.trim_size.width_mm.max(1.0);
    let trim_h = geom.trim_size.height_mm.max(1.0);
    let cols_u = page_cols.max(1);
    let rows_u = page_rows.max(1);
    let cols_f = f64::from(cols_u);
    let rows_f = f64::from(rows_u);
    let raw_gap = margins.cell_gap_mm.max(0.0);

    let area_w = (trim_w - margins.outer_mm - margins.inner_gutter_mm).max(1.0);
    let max_gap_x = if cols_u > 1 {
        ((area_w - cols_f * 0.5) / f64::from(cols_u - 1)).max(0.0)
    } else {
        0.0
    };
    let gap_x = raw_gap.min(max_gap_x);
    let cell_w = ((area_w - f64::from(cols_u.saturating_sub(1)) * gap_x) / cols_f).max(0.5);
    let step_x = (cell_w + gap_x).max(0.5);

    let col = if x_mm < trim_w {
        let local_x = (x_mm - margins.outer_mm + gap_x * 0.5).max(0.0);
        ((local_x / step_x).floor() as u8).min(cols_u.saturating_sub(1))
    } else {
        let local_x = (x_mm - (trim_w + margins.inner_gutter_mm) + gap_x * 0.5).max(0.0);
        cols_u.saturating_add(((local_x / step_x).floor() as u8).min(cols_u.saturating_sub(1)))
    };

    let area_y0 = margins.top_mm;
    let area_h = (trim_h - margins.top_mm - margins.bottom_mm).max(1.0);
    let max_gap_y = if rows_u > 1 {
        ((area_h - rows_f * 0.5) / f64::from(rows_u - 1)).max(0.0)
    } else {
        0.0
    };
    let gap_y = raw_gap.min(max_gap_y);
    let cell_h = ((area_h - f64::from(rows_u.saturating_sub(1)) * gap_y) / rows_f).max(0.5);
    let step_y = (cell_h + gap_y).max(0.5);
    let local_y = (y_mm - area_y0 + gap_y * 0.5).max(0.0);
    let row = ((local_y / step_y).floor() as u8).min(rows_u.saturating_sub(1));

    (
        col.min(cols_u.saturating_mul(2).saturating_sub(1)),
        row.min(rows_u.saturating_sub(1)),
    )
}

/// Moves a vertical divider column (`old_col -> new_col`) shared between adjacent slots on a spread,
/// shrinking one side and expanding the other while keeping all frames snapped to the grid.
pub fn move_vertical_divider(
    project: &mut ZineProject,
    spread_index: usize,
    old_col: u8,
    new_col: u8,
) -> Result<usize, GridError> {
    let max_cols = project.page_grid_cols.saturating_mul(2);
    if new_col == 0 || new_col >= max_cols {
        return Err(GridError::OutOfBounds {
            col: new_col,
            row: 0,
            col_span: 1,
            row_span: 1,
            max_cols,
            max_rows: project.page_grid_rows,
        });
    }
    let allow_gutter = is_gutter_crossing_allowed(project, spread_index);
    let page_cols = project.page_grid_cols;
    let gutter_rule = project.gutter_rule;

    let Some(spread) = project.spreads.get(spread_index) else {
        return Ok(0);
    };

    // Dry-run validation first so the mutation is atomic.
    let mut updated: Vec<(usize, GridRect)> = Vec::new();
    for (idx, slot) in spread.image_slots.iter().enumerate() {
        let mut g = slot.grid;
        let end = g.col.saturating_add(g.col_span);
        if end == old_col {
            if new_col <= g.col {
                return Err(GridError::OutOfBounds {
                    col: g.col,
                    row: g.row,
                    col_span: 0,
                    row_span: g.row_span,
                    max_cols,
                    max_rows: project.page_grid_rows,
                });
            }
            g.col_span = new_col - g.col;
            if g.crosses_gutter(page_cols) && !allow_gutter {
                return Err(GridError::GutterCrossingForbidden {
                    spread_index,
                    rule: gutter_rule,
                });
            }
            updated.push((idx, g));
        } else if g.col == old_col {
            if new_col >= end {
                return Err(GridError::OutOfBounds {
                    col: new_col,
                    row: g.row,
                    col_span: 0,
                    row_span: g.row_span,
                    max_cols,
                    max_rows: project.page_grid_rows,
                });
            }
            g.col = new_col;
            g.col_span = end - new_col;
            if g.crosses_gutter(page_cols) && !allow_gutter {
                return Err(GridError::GutterCrossingForbidden {
                    spread_index,
                    rule: gutter_rule,
                });
            }
            updated.push((idx, g));
        }
    }

    let count = updated.len();
    if let Some(spread_mut) = project.spreads.get_mut(spread_index) {
        for (idx, g) in updated {
            if let Some(slot) = spread_mut.image_slots.get_mut(idx) {
                slot.grid = g;
            }
        }
    }
    Ok(count)
}

/// Curated built-in template identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BuiltinTemplate {
    /// Front cover: large hero image + title & subtitle below.
    CoverClassicTitle,
    /// Front cover: full-bleed hero image + title overlay.
    CoverFullBleed,
    /// Single fine-art photo centered with generous white margin.
    SingleClassic,
    /// Full-bleed single-page photo.
    SingleFullBleed,
    /// Single photo with minimalist caption below.
    SingleWithCaption,
    /// Two stacked horizontal photos on one page.
    TwoUpVertical,
    /// Two side-by-side photos on one page.
    TwoUpHorizontal,
    /// Asymmetric editorial pair (8 cols + 4 cols on a 12-col page).
    EditorialAsymmetric,
    /// Full-spread image across the spine respecting outer/top/bottom page margins (center spread only by default).
    CenterSpread,
    /// Full-bleed panorama across the spine extending into outer bleed (center spread only by default).
    CenterSpreadPanorama,
    /// Colophon / Impressum text page.
    ColophonPage,
    /// Intentionally blank page (breathing space).
    BlankPage,
}

impl BuiltinTemplate {
    pub const ALL: [Self; 12] = [
        Self::CoverClassicTitle,
        Self::CoverFullBleed,
        Self::SingleClassic,
        Self::SingleFullBleed,
        Self::SingleWithCaption,
        Self::TwoUpVertical,
        Self::TwoUpHorizontal,
        Self::EditorialAsymmetric,
        Self::CenterSpread,
        Self::CenterSpreadPanorama,
        Self::ColophonPage,
        Self::BlankPage,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::CoverClassicTitle => "cover-classic-title",
            Self::CoverFullBleed => "cover-full-bleed",
            Self::SingleClassic => "single-classic",
            Self::SingleFullBleed => "single-full-bleed",
            Self::SingleWithCaption => "single-with-caption",
            Self::TwoUpVertical => "two-up-vertical",
            Self::TwoUpHorizontal => "two-up-horizontal",
            Self::EditorialAsymmetric => "editorial-asymmetric",
            Self::CenterSpread => "center-spread",
            Self::CenterSpreadPanorama => "center-spread-panorama",
            Self::ColophonPage => "colophon-page",
            Self::BlankPage => "blank-page",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == id)
    }

    pub fn is_full_spread(self) -> bool {
        matches!(self, Self::CenterSpread | Self::CenterSpreadPanorama)
    }
}

/// User-saved custom layout template preset (stored as JSON in `~/.config/lumazine/templates/`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserTemplatePreset {
    pub id: String,
    pub name: String,
    pub margins: PageMarginsMm,
    pub image_rects: Vec<(GridRect, BleedEdges)>,
    pub text_rects: Vec<(TextSlotRole, GridRect)>,
}

impl UserTemplatePreset {
    /// Captures the current spread's grid geometry as a reusable user preset.
    pub fn capture_from_spread(
        id: impl Into<String>,
        name: impl Into<String>,
        spread: &Spread,
        margins: PageMarginsMm,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            margins,
            image_rects: spread
                .image_slots
                .iter()
                .map(|s| (s.grid, s.bleed_edges))
                .collect(),
            text_rects: spread.text_slots.iter().map(|t| (t.role, t.grid)).collect(),
        }
    }
}

/// Frames of a built-in layout in grid cells: image frames (with bleed edges) and text frames.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutFrames {
    pub images: Vec<(GridRect, BleedEdges)>,
    pub texts: Vec<GridRect>,
}

/// The frames `template` creates on `side` (a full-spread layout spans both pages), e.g. for a
/// preview.
#[must_use]
pub fn layout_frames(
    template: BuiltinTemplate,
    page_cols: u8,
    page_rows: u8,
    side: PageSide,
) -> LayoutFrames {
    if template.is_full_spread() {
        return LayoutFrames {
            images: vec![(
                GridRect::new(0, 0, page_cols.saturating_mul(2), page_rows),
                spread_template_bleed(template),
            )],
            texts: Vec::new(),
        };
    }
    let col_offset = match side {
        PageSide::Left => 0,
        PageSide::Right => page_cols,
    };
    let (images, texts) = page_template_specs(template, page_cols, page_rows, col_offset);
    LayoutFrames {
        images,
        texts: texts.into_iter().map(|(_, grid, _)| grid).collect(),
    }
}

fn spread_template_bleed(template: BuiltinTemplate) -> BleedEdges {
    match template {
        BuiltinTemplate::CenterSpreadPanorama => BleedEdges::ALL,
        _ => BleedEdges::NONE,
    }
}

/// Reading order of frames: top to bottom, then left to right.
fn reading_order(grid: GridRect) -> (u8, u8) {
    (grid.row, grid.col)
}

/// Applies a single-page built-in template to either the `Left` or `Right` page of `spread_index`.
///
/// The page's content moves into the new frames in reading order: photos into the image frames,
/// texts (with their format and style) into the text frames; only frames left empty get a
/// placeholder text. Photos without a frame go back to the pool (unplaced); texts without a frame
/// stay where they are. Full-spread frames are replaced as well.
pub fn apply_page_template(
    project: &mut ZineProject,
    spread_index: usize,
    side: PageSide,
    template: BuiltinTemplate,
) -> Result<(), GridError> {
    if template.is_full_spread() {
        return apply_spread_template(project, spread_index, template);
    }

    let page_cols = project.page_grid_cols;
    let page_rows = project.page_grid_rows;
    let col_offset = match side {
        PageSide::Left => 0,
        PageSide::Right => page_cols,
    };
    let on_this_page = |grid: GridRect| {
        grid.crosses_gutter(page_cols)
            || match side {
                PageSide::Left => grid.is_left_page_only(page_cols),
                PageSide::Right => grid.is_right_page_only(page_cols),
            }
    };

    let Some(spread) = project.spreads.get_mut(spread_index) else {
        return Err(GridError::UnknownTemplate(template.id().to_string()));
    };

    // Take this page's frames out of the spread, in reading order.
    let (mut old_images, kept_images): (Vec<_>, Vec<_>) = std::mem::take(&mut spread.image_slots)
        .into_iter()
        .partition(|s| on_this_page(s.grid));
    spread.image_slots = kept_images;
    old_images.sort_by_key(|s| reading_order(s.grid));
    let (mut old_texts, kept_texts): (Vec<_>, Vec<_>) = std::mem::take(&mut spread.text_slots)
        .into_iter()
        .partition(|t| on_this_page(t.grid));
    spread.text_slots = kept_texts;
    old_texts.sort_by_key(|t| reading_order(t.grid));

    let assets: Vec<_> = old_images.iter().filter_map(|s| s.asset_id).collect();
    let (img_specs, txt_specs) = page_template_specs(template, page_cols, page_rows, col_offset);

    let mut new_img_slots = Vec::with_capacity(img_specs.len());
    for (idx, (grid, bleed)) in img_specs.into_iter().enumerate() {
        let id = project.alloc_slot_id();
        let mut slot = ImageSlot::empty(id, grid);
        slot.bleed_edges = bleed;
        slot.asset_id = assets.get(idx).copied();
        new_img_slots.push(slot);
    }

    let mut old_texts = old_texts.into_iter();
    let mut new_txt_slots = Vec::with_capacity(txt_specs.len());
    let project_title = project.title.clone();
    for (role, grid, default_text) in txt_specs {
        if let Some(mut moved) = old_texts.next() {
            moved.grid = grid;
            new_txt_slots.push(moved);
            continue;
        }
        let id = project.alloc_slot_id();
        let text = if role == TextSlotRole::CoverTitle && !project_title.is_empty() {
            project_title.clone()
        } else {
            default_text.to_string()
        };
        new_txt_slots.push(TextSlot::new(id, role, grid, text));
    }
    // Texts without a new frame stay where they were.
    new_txt_slots.extend(old_texts);

    if let Some(spread_mut) = project.spreads.get_mut(spread_index) {
        spread_mut.image_slots.extend(new_img_slots);
        spread_mut.text_slots.extend(new_txt_slots);
        spread_mut.template_id = Some(template.id().to_string());
        let layout = Some(template.id().to_string());
        // A full-spread layout no longer holds on the other page either.
        let other = match side {
            PageSide::Left => &mut spread_mut.right_layout,
            PageSide::Right => &mut spread_mut.left_layout,
        };
        if other
            .as_deref()
            .and_then(BuiltinTemplate::from_id)
            .is_some_and(BuiltinTemplate::is_full_spread)
        {
            *other = None;
        }
        match side {
            PageSide::Left => spread_mut.left_layout = layout,
            PageSide::Right => spread_mut.right_layout = layout,
        }
    }

    Ok(())
}

/// Applies a full-spread template (`CenterSpread` or `CenterSpreadPanorama`) across both pages of
/// `spread_index`. The first photo (reading order) moves into the spread frame, the others go back
/// to the pool; texts stay where they are.
pub fn apply_spread_template(
    project: &mut ZineProject,
    spread_index: usize,
    template: BuiltinTemplate,
) -> Result<(), GridError> {
    if template.is_full_spread() && !is_gutter_crossing_allowed(project, spread_index) {
        return Err(GridError::GutterCrossingForbidden {
            spread_index,
            rule: project.gutter_rule,
        });
    }

    let page_cols = project.page_grid_cols;
    let page_rows = project.page_grid_rows;
    let preserved_asset = project.spreads.get(spread_index).and_then(|s| {
        let mut slots: Vec<_> = s.image_slots.iter().collect();
        slots.sort_by_key(|slot| reading_order(slot.grid));
        slots.into_iter().find_map(|slot| slot.asset_id)
    });

    let slot_id = project.alloc_slot_id();
    let mut slot = ImageSlot::empty(
        slot_id,
        GridRect::new(0, 0, page_cols.saturating_mul(2), page_rows),
    );
    slot.bleed_edges = spread_template_bleed(template);
    slot.asset_id = preserved_asset;

    if let Some(spread_mut) = project.spreads.get_mut(spread_index) {
        spread_mut.image_slots.clear();
        spread_mut.image_slots.push(slot);
        spread_mut.template_id = Some(template.id().to_string());
        spread_mut.left_layout = Some(template.id().to_string());
        spread_mut.right_layout = Some(template.id().to_string());
    }
    Ok(())
}

type PageTemplateSpecs = (
    Vec<(GridRect, BleedEdges)>,
    Vec<(TextSlotRole, GridRect, &'static str)>,
);

fn page_template_specs(
    template: BuiltinTemplate,
    cols: u8,
    rows: u8,
    col_off: u8,
) -> PageTemplateSpecs {
    let half_c = cols / 2;
    let half_r = rows / 2;
    match template {
        BuiltinTemplate::CoverClassicTitle => (
            vec![(
                GridRect::new(col_off, 0, cols, rows.saturating_sub(3).max(1)),
                BleedEdges::NONE,
            )],
            vec![
                (
                    TextSlotRole::CoverTitle,
                    GridRect::new(col_off, rows.saturating_sub(3), cols, 2),
                    "Zine Title",
                ),
                (
                    TextSlotRole::CoverSubtitle,
                    GridRect::new(col_off, rows.saturating_sub(1), cols, 1),
                    "Fine Art Edition",
                ),
            ],
        ),
        BuiltinTemplate::CoverFullBleed => (
            vec![(GridRect::new(col_off, 0, cols, rows), BleedEdges::ALL)],
            vec![(
                TextSlotRole::CoverTitle,
                GridRect::new(
                    col_off + 1,
                    rows.saturating_sub(3),
                    cols.saturating_sub(2),
                    2,
                ),
                "Zine Title",
            )],
        ),
        BuiltinTemplate::SingleClassic => (
            vec![(GridRect::new(col_off, 0, cols, rows), BleedEdges::NONE)],
            vec![],
        ),
        BuiltinTemplate::SingleFullBleed => (
            vec![(GridRect::new(col_off, 0, cols, rows), BleedEdges::ALL)],
            vec![],
        ),
        BuiltinTemplate::SingleWithCaption => (
            vec![(
                GridRect::new(col_off, 0, cols, rows.saturating_sub(2).max(1)),
                BleedEdges::NONE,
            )],
            vec![(
                TextSlotRole::Caption,
                GridRect::new(col_off, rows.saturating_sub(2), cols, 2),
                "Caption",
            )],
        ),
        BuiltinTemplate::TwoUpVertical => (
            vec![
                (GridRect::new(col_off, 0, cols, half_r), BleedEdges::NONE),
                (
                    GridRect::new(col_off, half_r, cols, rows.saturating_sub(half_r)),
                    BleedEdges::NONE,
                ),
            ],
            vec![],
        ),
        BuiltinTemplate::TwoUpHorizontal => (
            vec![
                (GridRect::new(col_off, 0, half_c, rows), BleedEdges::NONE),
                (
                    GridRect::new(col_off + half_c, 0, cols.saturating_sub(half_c), rows),
                    BleedEdges::NONE,
                ),
            ],
            vec![],
        ),
        BuiltinTemplate::EditorialAsymmetric => {
            let main_c = (cols * 2) / 3;
            (
                vec![
                    (GridRect::new(col_off, 0, main_c, rows), BleedEdges::NONE),
                    (
                        GridRect::new(
                            col_off + main_c,
                            2,
                            cols.saturating_sub(main_c),
                            rows.saturating_sub(4),
                        ),
                        BleedEdges::NONE,
                    ),
                ],
                vec![],
            )
        }
        BuiltinTemplate::ColophonPage => (
            vec![],
            vec![(
                TextSlotRole::Colophon,
                GridRect::new(
                    col_off + 1,
                    rows.saturating_sub(4),
                    cols.saturating_sub(2),
                    4,
                ),
                "Printed on Epson SureColor SC-P900 with LumaZine",
            )],
        ),
        BuiltinTemplate::BlankPage
        | BuiltinTemplate::CenterSpread
        | BuiltinTemplate::CenterSpreadPanorama => (vec![], vec![]),
    }
}

// ------------------------------------------------------------------ interactive frame drags

/// A handle of a selected frame: corners and edge midpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GridHandle {
    Nw,
    Ne,
    Sw,
    Se,
    N,
    S,
    W,
    E,
}

impl GridHandle {
    pub const ALL: [Self; 8] = [
        Self::Nw,
        Self::Ne,
        Self::Sw,
        Self::Se,
        Self::N,
        Self::S,
        Self::W,
        Self::E,
    ];

    /// Position of the handle on `rect` (any unit).
    #[must_use]
    pub fn position(self, rect: RectMm) -> (f64, f64) {
        let (l, t) = (rect.x_mm, rect.y_mm);
        let (r, b) = (rect.x_mm + rect.width_mm, rect.y_mm + rect.height_mm);
        let (cx, cy) = (l + rect.width_mm * 0.5, t + rect.height_mm * 0.5);
        match self {
            Self::Nw => (l, t),
            Self::Ne => (r, t),
            Self::Sw => (l, b),
            Self::Se => (r, b),
            Self::N => (cx, t),
            Self::S => (cx, b),
            Self::W => (l, cy),
            Self::E => (r, cy),
        }
    }
}

/// The grid rectangle a frame `orig` gets while its `handle` is dragged to cell `(cc, cr)`:
/// at least one cell, inside the spread, and not across the spine unless `allow_gutter`.
#[must_use]
pub fn grid_resize_candidate(
    orig: GridRect,
    handle: GridHandle,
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
        GridHandle::Nw => (
            cc.min(orig_r.saturating_sub(1)),
            orig_r,
            cr.min(orig_b.saturating_sub(1)),
            orig_b,
        ),
        GridHandle::Ne => (
            orig.col,
            cc.saturating_add(1).clamp(orig.col + 1, max_c),
            cr.min(orig_b.saturating_sub(1)),
            orig_b,
        ),
        GridHandle::Sw => (
            cc.min(orig_r.saturating_sub(1)),
            orig_r,
            orig.row,
            cr.saturating_add(1).clamp(orig.row + 1, page_rows),
        ),
        GridHandle::Se => (
            orig.col,
            cc.saturating_add(1).clamp(orig.col + 1, max_c),
            orig.row,
            cr.saturating_add(1).clamp(orig.row + 1, page_rows),
        ),
        GridHandle::N => (orig.col, orig_r, cr.min(orig_b.saturating_sub(1)), orig_b),
        GridHandle::S => (
            orig.col,
            orig_r,
            orig.row,
            cr.saturating_add(1).clamp(orig.row + 1, page_rows),
        ),
        GridHandle::W => (cc.min(orig_r.saturating_sub(1)), orig_r, orig.row, orig_b),
        GridHandle::E => (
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
#[must_use]
pub fn grid_move_candidate(
    orig: GridRect,
    orig_rect_mm: RectMm,
    grab_mm: (f64, f64),
    cur_mm: (f64, f64),
    geom: &ZineGeometry,
    margins: PageMarginsMm,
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
    fn center_spread_allows_gutter_crossing_while_other_spreads_forbid_it() {
        let mut proj = ZineProject::new("Gutter Test", ZineGeometry::default(), 12).expect("valid");
        // 12 pages -> center spread is index 3 (pages 6-7)
        assert_eq!(proj.center_spread_index(), 3);

        // Spread 1 (pages 2-3): must reject CenterSpreadPanorama and CenterSpread
        let err = apply_spread_template(&mut proj, 1, BuiltinTemplate::CenterSpreadPanorama)
            .expect_err("non-center spread must forbid gutter crossing");
        assert!(matches!(err, GridError::GutterCrossingForbidden { .. }));
        let err2 = apply_spread_template(&mut proj, 1, BuiltinTemplate::CenterSpread)
            .expect_err("non-center spread must forbid CenterSpread");
        assert!(matches!(err2, GridError::GutterCrossingForbidden { .. }));

        // Spread 3 (center spread): CenterSpread respects page margins
        apply_spread_template(&mut proj, 3, BuiltinTemplate::CenterSpread)
            .expect("center spread allows CenterSpread");
        let solved_m = solve_spread_layout(&proj, 3).expect("solved");
        assert_eq!(solved_m.image_rects.len(), 1);
        assert!(solved_m.image_rects[0].crosses_gutter);
        let r = solved_m.image_rects[0].rect_mm;
        let m = proj.default_margins;
        assert!((r.x_mm - m.outer_mm).abs() < 1e-6);
        assert!((r.y_mm - m.top_mm).abs() < 1e-6);
        assert!(
            (r.width_mm - (proj.geometry.spread_size().width_mm - 2.0 * m.outer_mm)).abs() < 1e-6
        );
        assert!(
            (r.height_mm - (proj.geometry.trim_size.height_mm - m.top_mm - m.bottom_mm)).abs()
                < 1e-6
        );

        // Spread 3: CenterSpreadPanorama extends into bleed
        apply_spread_template(&mut proj, 3, BuiltinTemplate::CenterSpreadPanorama)
            .expect("center spread allows panorama");
        let solved = solve_spread_layout(&proj, 3).expect("solved");
        assert_eq!(solved.image_rects.len(), 1);
        assert!(solved.image_rects[0].crosses_gutter);
        assert!(solved.image_rects[0].rect_mm.x_mm < 0.0);
        assert!(solved.gutter_warnings.is_empty());
    }

    #[test]
    fn switching_away_from_center_spread_panorama_removes_full_spread_frame() {
        let mut proj = ZineProject::new("Switch Away", ZineGeometry::default(), 12).expect("valid");
        let asset = lumazine_doc::AssetId(99);
        apply_spread_template(&mut proj, 3, BuiltinTemplate::CenterSpreadPanorama)
            .expect("panorama");
        proj.spreads[3].image_slots[0].asset_id = Some(asset);

        // Applying a single-page template to Left must remove the full-spread slot and keep the photo
        apply_page_template(&mut proj, 3, PageSide::Left, BuiltinTemplate::SingleClassic)
            .expect("switch to single-classic");
        assert_eq!(proj.spreads[3].image_slots.len(), 1);
        assert!(
            !proj.spreads[3].image_slots[0]
                .grid
                .crosses_gutter(proj.page_grid_cols)
        );
        assert!(
            proj.spreads[3].image_slots[0]
                .grid
                .is_left_page_only(proj.page_grid_cols)
        );
        assert_eq!(proj.spreads[3].image_slots[0].asset_id, Some(asset));
    }

    #[test]
    fn move_vertical_divider_adjusts_adjacent_slots_atomically() {
        let mut proj = ZineProject::new("Divider", ZineGeometry::default(), 8).expect("valid");
        apply_page_template(
            &mut proj,
            1,
            PageSide::Left,
            BuiltinTemplate::TwoUpHorizontal,
        )
        .expect("apply");
        assert_eq!(proj.spreads[1].image_slots.len(), 2);
        assert_eq!(
            proj.spreads[1].image_slots[0].grid,
            GridRect::new(0, 0, 6, 12)
        );
        assert_eq!(
            proj.spreads[1].image_slots[1].grid,
            GridRect::new(6, 0, 6, 12)
        );

        let moved = move_vertical_divider(&mut proj, 1, 6, 8).expect("move divider");
        assert_eq!(moved, 2);
        assert_eq!(
            proj.spreads[1].image_slots[0].grid,
            GridRect::new(0, 0, 8, 12)
        );
        assert_eq!(
            proj.spreads[1].image_slots[1].grid,
            GridRect::new(8, 0, 4, 12)
        );
    }

    #[test]
    fn switching_template_preserves_assigned_photo() {
        let mut proj = ZineProject::new("Preserve", ZineGeometry::default(), 8).expect("valid");
        apply_page_template(
            &mut proj,
            1,
            PageSide::Right,
            BuiltinTemplate::SingleClassic,
        )
        .expect("apply");
        let asset = lumazine_doc::AssetId(42);
        proj.spreads[1].image_slots[0].asset_id = Some(asset);

        apply_page_template(
            &mut proj,
            1,
            PageSide::Right,
            BuiltinTemplate::SingleWithCaption,
        )
        .expect("switch template");
        assert_eq!(proj.spreads[1].image_slots[0].asset_id, Some(asset));
        assert_eq!(proj.spreads[1].text_slots.len(), 1);
    }

    #[test]
    fn switching_layout_moves_texts_into_the_new_frames_and_keeps_extra_ones() {
        let mut proj = ZineProject::new("Texts", ZineGeometry::default(), 8).expect("valid");
        apply_page_template(
            &mut proj,
            1,
            PageSide::Right,
            BuiltinTemplate::SingleWithCaption,
        )
        .expect("apply");
        let caption = &mut proj.spreads[1].text_slots[0];
        caption.text = "My caption".into();
        caption.font_size_pt = 13.0;
        let caption_id = caption.id;

        // The caption moves into the new layout's text frame, with its format.
        apply_page_template(
            &mut proj,
            1,
            PageSide::Right,
            BuiltinTemplate::CoverClassicTitle,
        )
        .expect("switch");
        let spread = &proj.spreads[1];
        assert_eq!(spread.text_slots.len(), 2);
        let moved = spread.find_text_slot(caption_id).expect("caption kept");
        assert_eq!(moved.text, "My caption");
        assert!((moved.font_size_pt - 13.0).abs() < f32::EPSILON);
        // The second text frame gets a placeholder.
        assert!(spread.text_slots.iter().any(|t| t.id != caption_id));
        assert_eq!(spread.right_layout.as_deref(), Some("cover-classic-title"));

        // A layout without text frames keeps the texts where they are.
        let before: Vec<_> = proj.spreads[1]
            .text_slots
            .iter()
            .map(|t| (t.id, t.grid))
            .collect();
        apply_page_template(
            &mut proj,
            1,
            PageSide::Right,
            BuiltinTemplate::SingleClassic,
        )
        .expect("switch");
        let after: Vec<_> = proj.spreads[1]
            .text_slots
            .iter()
            .map(|t| (t.id, t.grid))
            .collect();
        assert_eq!(before, after);
        assert_eq!(proj.spreads[1].image_slots.len(), 1);
    }

    #[test]
    fn layout_frames_place_frames_on_the_requested_page() {
        let cols = 6;
        let left = layout_frames(BuiltinTemplate::TwoUpHorizontal, cols, 8, PageSide::Left);
        let right = layout_frames(BuiltinTemplate::TwoUpHorizontal, cols, 8, PageSide::Right);
        assert_eq!(left.images.len(), 2);
        assert!(left.images.iter().all(|(g, _)| g.is_left_page_only(cols)));
        assert!(right.images.iter().all(|(g, _)| g.is_right_page_only(cols)));
        let spread = layout_frames(BuiltinTemplate::CenterSpread, cols, 8, PageSide::Left);
        assert!(spread.images[0].0.crosses_gutter(cols));
    }

    #[test]
    fn spread_layout_keeps_texts_and_marks_both_pages() {
        let mut proj = ZineProject::new("Spread", ZineGeometry::default(), 12).expect("valid");
        let center = proj.center_spread_index();
        apply_page_template(
            &mut proj,
            center,
            PageSide::Left,
            BuiltinTemplate::SingleWithCaption,
        )
        .expect("apply");
        apply_spread_template(&mut proj, center, BuiltinTemplate::CenterSpread).expect("spread");
        let spread = &proj.spreads[center];
        assert_eq!(spread.text_slots.len(), 1);
        assert_eq!(spread.left_layout.as_deref(), Some("center-spread"));
        assert_eq!(spread.right_layout.as_deref(), Some("center-spread"));
        // A page layout afterwards clears the spread layout of the other page.
        apply_page_template(
            &mut proj,
            center,
            PageSide::Right,
            BuiltinTemplate::SingleClassic,
        )
        .expect("page");
        assert_eq!(proj.spreads[center].left_layout, None);
    }

    #[test]
    fn all_grid_cells_have_equal_size_with_gap() {
        let geom = ZineGeometry::default();
        let margins = PageMarginsMm {
            outer_mm: 12.0,
            inner_gutter_mm: 10.0,
            top_mm: 12.0,
            bottom_mm: 16.0,
            cell_gap_mm: 4.0,
        };
        let first = project_grid_rect_mm(
            GridRect::new(0, 0, 1, 1),
            BleedEdges::NONE,
            &geom,
            margins,
            12,
            12,
        );
        for c in 0..24u8 {
            for r in 0..12u8 {
                let cell = project_grid_rect_mm(
                    GridRect::new(c, r, 1, 1),
                    BleedEdges::NONE,
                    &geom,
                    margins,
                    12,
                    12,
                );
                assert!(
                    (cell.width_mm - first.width_mm).abs() < 1e-6,
                    "cell ({c},{r}) width {} != {}",
                    cell.width_mm,
                    first.width_mm
                );
                assert!(
                    (cell.height_mm - first.height_mm).abs() < 1e-6,
                    "cell ({c},{r}) height {} != {}",
                    cell.height_mm,
                    first.height_mm
                );
            }
        }
    }
}
