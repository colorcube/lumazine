//! L2 Saddle-Stitch Imposition Engine (`lumazine-impose`).
//!
//! Computes physical sheet pairings (`N % 4 == 0`), centers the `(2 × trim_w) × trim_h`
//! booklet spread on `sheet_size`, applies manual duplex X/Y offset calibration on back sides,
//! calculates spine-safe bleed clipping boxes, generates exterior crop & center fold marks,
//! and plans guided manual duplex passes (Cover Front/Back, Inner Fronts/Backs).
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

use lumaprint_geom::{RectMm, SizeMm};
use lumazine_doc::{DuplexFlip, MarkMode, PrintSetup, ZineGeometry, ZineProject};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Imposition errors.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ImposeError {
    #[error("page count {0} must be at least 4 and divisible by 4")]
    InvalidPageCount(usize),
    #[error(
        "booklet spread ({spread_w:.1}x{spread_h:.1} mm) exceeds sheet ({sheet_w:.1}x{sheet_h:.1} mm)"
    )]
    SpreadExceedsSheet {
        spread_w: f64,
        spread_h: f64,
        sheet_w: f64,
        sheet_h: f64,
    },
}

/// Which physical side of a sheet is being printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SheetSide {
    /// Pass 1 (Schöndruck).
    Front,
    /// Pass 2 (Widerdruck — receives `duplex_offset_mm`).
    Back,
}

/// Pairing of two logical 1-based page numbers placed side-by-side on one sheet side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetSidePages {
    /// 0-based physical sheet index (`0` = outer cover sheet, `S - 1` = innermost center sheet).
    pub sheet_index: usize,
    pub side: SheetSide,
    pub is_cover_sheet: bool,
    /// 1-based logical page number on the left half of the sheet.
    pub left_page: usize,
    /// 1-based logical page number on the right half of the sheet.
    pub right_page: usize,
}

/// Complete physical sheet (Front + Back).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImposedSheet {
    pub sheet_index: usize,
    pub is_cover_sheet: bool,
    pub front: SheetSidePages,
    pub back: SheetSidePages,
}

/// Computes the exact saddle-stitch imposition table for `page_count` pages (`>= 4`, divisible by 4).
///
/// For $N$ pages ($S = N / 4$ physical sheets), sheet $k \in \{0, \dots, S-1\}$ carries:
/// - Front: Left = $N - 2k$, Right = $2k + 1$
/// - Back:  Left = $2k + 2$, Right = $N - 2k - 1$
pub fn impose_saddle_stitch(page_count: usize) -> Result<Vec<ImposedSheet>, ImposeError> {
    if page_count < 4 || !page_count.is_multiple_of(4) {
        return Err(ImposeError::InvalidPageCount(page_count));
    }
    let sheet_count = page_count / 4;
    let mut sheets = Vec::with_capacity(sheet_count);
    for k in 0..sheet_count {
        let is_cover = k == 0;
        let front = SheetSidePages {
            sheet_index: k,
            side: SheetSide::Front,
            is_cover_sheet: is_cover,
            left_page: page_count - 2 * k,
            right_page: 2 * k + 1,
        };
        let back = SheetSidePages {
            sheet_index: k,
            side: SheetSide::Back,
            is_cover_sheet: is_cover,
            left_page: 2 * k + 2,
            right_page: page_count - 2 * k - 1,
        };
        sheets.push(ImposedSheet {
            sheet_index: k,
            is_cover_sheet: is_cover,
            front,
            back,
        });
    }
    Ok(sheets)
}

/// A hairline mark segment in physical sheet coordinates (`mm`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MarkLineMm {
    pub x0_mm: f64,
    pub y0_mm: f64,
    pub x1_mm: f64,
    pub y1_mm: f64,
    pub is_fold_mark: bool,
}

/// Exact physical placement of one sheet side on `sheet_size`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolvedSheetSide {
    pub pages: SheetSidePages,
    pub sheet_size_mm: SizeMm,
    /// Whether the rendered sheet should be rotated 180° (for `DuplexFlip::LongEdge` on Back sides).
    pub rotate_180: bool,
    /// Trimmed rectangle of the left page in sheet coordinates.
    pub left_trim_mm: RectMm,
    /// Trimmed rectangle of the right page in sheet coordinates.
    pub right_trim_mm: RectMm,
    /// Clipping rectangle for the left page (allows `bleed_mm` on outer Left/Top/Bottom, hard-clipped at center spine).
    pub left_clip_mm: RectMm,
    /// Clipping rectangle for the right page (allows `bleed_mm` on outer Right/Top/Bottom, hard-clipped at center spine).
    pub right_clip_mm: RectMm,
    /// Exact X coordinate of the center fold/spine line on the sheet.
    pub spine_x_mm: f64,
    /// Effective mark mode applied (auto-downgraded if crop marks don't fit).
    pub effective_mark_mode: MarkMode,
    /// Hairline crop and fold marks to draw on the sheet.
    pub marks: Vec<MarkLineMm>,
}

/// Computes exact 3-layer placement, bleed clipping boxes, duplex offset, and crop/fold marks
/// for one side of an imposed sheet.
pub fn solve_sheet_side(
    project: &ZineProject,
    pages: SheetSidePages,
) -> Result<SolvedSheetSide, ImposeError> {
    let geom = &project.geometry;
    let spread = geom.spread_size();
    let fit = project.sheet_fit_report();
    if !fit.fits_on_sheet {
        return Err(ImposeError::SpreadExceedsSheet {
            spread_w: spread.width_mm,
            spread_h: spread.height_mm,
            sheet_w: geom.sheet_size.width_mm,
            sheet_h: geom.sheet_size.height_mm,
        });
    }

    let ((dx, dy), rotate_180) = match pages.side {
        SheetSide::Front => ((0.0, 0.0), false),
        SheetSide::Back => back_side_placement(&project.print_setup),
    };

    let origin_x = (geom.sheet_size.width_mm - spread.width_mm) * 0.5 + dx;
    let origin_y = (geom.sheet_size.height_mm - spread.height_mm) * 0.5 + dy;
    let trim_w = geom.trim_size.width_mm;
    let trim_h = geom.trim_size.height_mm;
    let bleed = geom.bleed_mm.max(0.0);
    let spine_x_mm = origin_x + trim_w;

    let left_trim_mm = RectMm {
        x_mm: origin_x,
        y_mm: origin_y,
        width_mm: trim_w,
        height_mm: trim_h,
    };
    let right_trim_mm = RectMm {
        x_mm: spine_x_mm,
        y_mm: origin_y,
        width_mm: trim_w,
        height_mm: trim_h,
    };

    // Clip boxes: outer edges expand by `bleed` (clamped to sheet bounds),
    // while the center spine edge is strictly flush with `spine_x_mm` so neither page bleeds across.
    let left_x0 = (origin_x - bleed).max(0.0);
    let top_y0 = (origin_y - bleed).max(0.0);
    let bottom_y1 = (origin_y + trim_h + bleed).min(geom.sheet_size.height_mm);
    let right_x1 = (spine_x_mm + trim_w + bleed).min(geom.sheet_size.width_mm);

    let left_clip_mm = RectMm {
        x_mm: left_x0,
        y_mm: top_y0,
        width_mm: (spine_x_mm - left_x0).max(0.0),
        height_mm: (bottom_y1 - top_y0).max(0.0),
    };
    let right_clip_mm = RectMm {
        x_mm: spine_x_mm,
        y_mm: top_y0,
        width_mm: (right_x1 - spine_x_mm).max(0.0),
        height_mm: (bottom_y1 - top_y0).max(0.0),
    };

    let effective_mark_mode = match project.print_setup.mark_mode {
        MarkMode::Off => MarkMode::Off,
        MarkMode::FoldMarksOnly => {
            if fit.fold_marks_fit {
                MarkMode::FoldMarksOnly
            } else {
                MarkMode::Off
            }
        }
        MarkMode::CropAndFoldMarks => fit.recommended_marks,
    };

    let marks = compute_marks(
        geom,
        origin_x,
        origin_y,
        effective_mark_mode,
        project.print_setup.crop_mark_offset_mm,
        project.print_setup.crop_mark_length_mm,
    );

    Ok(SolvedSheetSide {
        pages,
        sheet_size_mm: geom.sheet_size,
        rotate_180,
        left_trim_mm,
        right_trim_mm,
        left_clip_mm,
        right_clip_mm,
        spine_x_mm,
        effective_mark_mode,
        marks,
    })
}

fn compute_marks(
    geom: &ZineGeometry,
    origin_x: f64,
    origin_y: f64,
    mode: MarkMode,
    offset_mm: f64,
    length_mm: f64,
) -> Vec<MarkLineMm> {
    if mode == MarkMode::Off {
        return Vec::new();
    }
    let spread = geom.spread_size();
    let x0 = origin_x;
    let x1 = origin_x + spread.width_mm;
    let y0 = origin_y;
    let y1 = origin_y + spread.height_mm;
    let spine_x = origin_x + geom.trim_size.width_mm;
    let sw = geom.sheet_size.width_mm;
    let sh = geom.sheet_size.height_mm;

    let mut marks = Vec::with_capacity(10);

    // Center fold marks (top and bottom of the spine).
    let top_y_start = (y0 - offset_mm).max(0.0);
    let top_y_end = (y0 - offset_mm - length_mm).max(0.0);
    if (top_y_start - top_y_end).abs() > 0.25 {
        marks.push(MarkLineMm {
            x0_mm: spine_x,
            y0_mm: top_y_end,
            x1_mm: spine_x,
            y1_mm: top_y_start,
            is_fold_mark: true,
        });
    } else {
        // Sheet matches trim height tightly: place subtle 3 mm inward fold ticks at top/bottom edge.
        marks.push(MarkLineMm {
            x0_mm: spine_x,
            y0_mm: y0,
            x1_mm: spine_x,
            y1_mm: (y0 + 3.0).min(sh),
            is_fold_mark: true,
        });
    }

    let bot_y_start = (y1 + offset_mm).min(sh);
    let bot_y_end = (y1 + offset_mm + length_mm).min(sh);
    if (bot_y_end - bot_y_start).abs() > 0.25 {
        marks.push(MarkLineMm {
            x0_mm: spine_x,
            y0_mm: bot_y_start,
            x1_mm: spine_x,
            y1_mm: bot_y_end,
            is_fold_mark: true,
        });
    } else {
        marks.push(MarkLineMm {
            x0_mm: spine_x,
            y0_mm: (y1 - 3.0).max(0.0),
            x1_mm: spine_x,
            y1_mm: y1,
            is_fold_mark: true,
        });
    }

    if mode == MarkMode::CropAndFoldMarks {
        // 4 outer corners × 2 perpendicular exterior ticks = 8 crop marks.
        let corners = [
            (x0, y0, -1.0_f64, -1.0_f64),
            (x1, y0, 1.0_f64, -1.0_f64),
            (x0, y1, -1.0_f64, 1.0_f64),
            (x1, y1, 1.0_f64, 1.0_f64),
        ];
        for (cx, cy, dx, dy) in corners {
            // Horizontal tick outside trim
            let hx0 = (cx + dx * offset_mm).clamp(0.0, sw);
            let hx1 = (cx + dx * (offset_mm + length_mm)).clamp(0.0, sw);
            if (hx1 - hx0).abs() > 0.25 {
                marks.push(MarkLineMm {
                    x0_mm: hx0,
                    y0_mm: cy,
                    x1_mm: hx1,
                    y1_mm: cy,
                    is_fold_mark: false,
                });
            }
            // Vertical tick outside trim
            let vy0 = (cy + dy * offset_mm).clamp(0.0, sh);
            let vy1 = (cy + dy * (offset_mm + length_mm)).clamp(0.0, sh);
            if (vy1 - vy0).abs() > 0.25 {
                marks.push(MarkLineMm {
                    x0_mm: cx,
                    y0_mm: vy0,
                    x1_mm: cx,
                    y1_mm: vy1,
                    is_fold_mark: false,
                });
            }
        }
    }

    marks
}

/// Guided manual duplex print pass category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PrintPassKind {
    CoverFront,
    CoverBack,
    InnerFronts,
    InnerBacks,
}

/// A single guided print pass containing the exact ordered list of sheet sides to spool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuidedPrintPass {
    pub kind: PrintPassKind,
    pub is_cover_paper: bool,
    pub sheet_sides: Vec<SheetSidePages>,
}

/// Builds the ordered manual duplex print passes for `project`.
///
/// - When `cover_paper` is configured separately, yields up to 4 passes:
///   `CoverFront`, `CoverBack`, `InnerFronts`, `InnerBacks`.
/// - When `cover_paper` is `None` (same paper for cover & inner), still separates cover/inner
///   only if requested; `build_print_passes` returns the 4 canonical passes (with empty `Inner*`
///   passes omitted for 4-page single-sheet zines).
pub fn build_print_passes(project: &ZineProject) -> Result<Vec<GuidedPrintPass>, ImposeError> {
    let sheets = impose_saddle_stitch(project.page_count)?;
    let mut passes = Vec::new();

    if let Some(cover) = sheets.first() {
        passes.push(GuidedPrintPass {
            kind: PrintPassKind::CoverFront,
            is_cover_paper: true,
            sheet_sides: vec![cover.front],
        });
        passes.push(GuidedPrintPass {
            kind: PrintPassKind::CoverBack,
            is_cover_paper: true,
            sheet_sides: vec![cover.back],
        });
    }

    if sheets.len() > 1 {
        let inner_fronts: Vec<_> = sheets.iter().skip(1).map(|s| s.front).collect();
        let mut inner_backs: Vec<_> = sheets.iter().skip(1).map(|s| s.back).collect();
        if project.print_setup.reverse_back_pass_order {
            inner_backs.reverse();
        }
        passes.push(GuidedPrintPass {
            kind: PrintPassKind::InnerFronts,
            is_cover_paper: false,
            sheet_sides: inner_fronts,
        });
        passes.push(GuidedPrintPass {
            kind: PrintPassKind::InnerBacks,
            is_cover_paper: false,
            sheet_sides: inner_backs,
        });
    }

    Ok(passes)
}

/// Where a back side lands on the sheet: the duplex offset, which moves the back in its own
/// reading orientation (as one reads the printed back), and whether the back is rotated 180°
/// because the stack is turned over around the long edge. The zine's back sides and the back of
/// the duplex calibration sheet both use it, so a measured offset applies to the zine as is.
#[must_use]
pub fn back_side_placement(setup: &PrintSetup) -> ((f64, f64), bool) {
    (
        setup.duplex_offset_mm,
        setup.duplex_flip == DuplexFlip::LongEdge,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn saddle_stitch_invariants_hold_for_all_valid_page_counts() {
        for n in [4usize, 8, 12, 16, 20, 32] {
            let sheets = impose_saddle_stitch(n).expect("valid page count");
            assert_eq!(sheets.len(), n / 4);

            // Cover sheet check
            assert!(sheets[0].is_cover_sheet);
            assert_eq!(sheets[0].front.left_page, n);
            assert_eq!(sheets[0].front.right_page, 1);
            assert_eq!(sheets[0].back.left_page, 2);
            assert_eq!(sheets[0].back.right_page, n - 1);

            // Center spread check (back side of innermost sheet)
            let last = sheets.last().expect("at least one sheet");
            assert_eq!(last.back.left_page, n / 2);
            assert_eq!(last.back.right_page, n / 2 + 1);

            // Bijection + sum = N + 1 invariant
            let mut seen = HashSet::new();
            for s in &sheets {
                for side in [s.front, s.back] {
                    assert_eq!(side.left_page + side.right_page, n + 1);
                    assert!(seen.insert(side.left_page));
                    assert!(seen.insert(side.right_page));
                }
            }
            assert_eq!(seen.len(), n);
        }
    }

    #[test]
    fn sheet_centering_bleed_clip_and_duplex_offset() {
        let mut proj = ZineProject::new("Duplex", ZineGeometry::default(), 8).expect("valid");
        proj.print_setup.duplex_offset_mm = (1.5, -0.8);

        let sheets = impose_saddle_stitch(8).expect("impose");
        let front = solve_sheet_side(&proj, sheets[0].front).expect("front");
        let back = solve_sheet_side(&proj, sheets[0].back).expect("back");

        // A4 (297x210) with 2x140=280x140 -> centered at (8.5, 35.0), spine at 148.5
        assert!((front.left_trim_mm.x_mm - 8.5).abs() < 1e-6);
        assert!((front.left_trim_mm.y_mm - 35.0).abs() < 1e-6);
        assert!((front.spine_x_mm - 148.5).abs() < 1e-6);

        // Spine hard-clipping: left clip ends exactly at spine_x, right clip starts at spine_x
        assert!(
            ((front.left_clip_mm.x_mm + front.left_clip_mm.width_mm) - front.spine_x_mm).abs()
                < 1e-6
        );
        assert!((front.right_clip_mm.x_mm - front.spine_x_mm).abs() < 1e-6);

        // Back side shifts by duplex_offset_mm
        assert!((back.left_trim_mm.x_mm - (8.5 + 1.5)).abs() < 1e-6);
        assert!((back.left_trim_mm.y_mm - (35.0 - 0.8)).abs() < 1e-6);

        // Marks: 2 fold marks + 8 crop marks = 10
        assert_eq!(front.effective_mark_mode, MarkMode::CropAndFoldMarks);
        assert_eq!(front.marks.len(), 10);
    }

    #[test]
    fn guided_print_passes_respect_reverse_back_order() {
        let mut proj = ZineProject::new("Passes", ZineGeometry::default(), 16).expect("valid");
        proj.print_setup.reverse_back_pass_order = true;
        let passes = build_print_passes(&proj).expect("passes");
        assert_eq!(passes.len(), 4);
        assert_eq!(passes[0].kind, PrintPassKind::CoverFront);
        assert_eq!(passes[1].kind, PrintPassKind::CoverBack);
        assert_eq!(passes[2].kind, PrintPassKind::InnerFronts);
        assert_eq!(passes[3].kind, PrintPassKind::InnerBacks);

        // Sheets 1, 2, 3 on front; reversed 3, 2, 1 on back
        assert_eq!(
            passes[2]
                .sheet_sides
                .iter()
                .map(|s| s.sheet_index)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(
            passes[3]
                .sheet_sides
                .iter()
                .map(|s| s.sheet_index)
                .collect::<Vec<_>>(),
            vec![3, 2, 1]
        );
    }
}
