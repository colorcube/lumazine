//! L3 Multithreaded 16-Bit Spread & Imposed Sheet Renderer (`lumazine-render`).
//!
//! Renders both logical editor spreads (`render_spread_16bit`) and physically imposed
//! print sheets (`render_sheet_side_16bit`) in full 16-bit RGB (`ImageBuffer16`), with:
//! - Parallel Lanczos3 image resampling (`rayon`) honoring `ImageFit`, `pan`, `zoom`, and 90° rotation
//! - Spine-safe bleed clipping on imposed sheets
//! - Text slots through `lumaprint-text` (same line breaks as on screen), blended in 16-bit
//! - Hairline exterior crop & center fold marks
//! - 16-bit `liblcms2` ICC transform, live softproof + paper-white simulation, and ABW toning
//! - Duplex X/Y alignment calibration target sheet generator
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

use lumaprint_cms::{IccProfile, WorkingColorSpace};
use lumaprint_color::{ColorError, ImageBuffer16, Rgb8, Rgb16};
use lumaprint_geom::{MM_PER_INCH, RectMm, SizeMm, mm_to_dots, place_image_in_frame};
use lumaprint_text::{AxisAlign, TextStyle};
use lumazine_doc::{AssetId, ImageFit, ImageSlot, PaperProfile, TextAlign, TextSlot, ZineProject};
use lumazine_grid::solve_spread_layout;
use lumazine_impose::{MarkLineMm, SolvedSheetSide};
use rayon::prelude::*;
use std::collections::HashMap;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RenderError {
    #[error("color buffer error: {0}")]
    Color(#[from] ColorError),
    #[error("spread index {0} out of range")]
    InvalidSpreadIndex(usize),
}

/// Decoded 16-bit source image cache keyed by `AssetId`.
pub type LoadedImageMap = HashMap<AssetId, (ImageBuffer16, WorkingColorSpace)>;

/// Renders a logical editor spread (`spread_index`) into a 16-bit RGB buffer at `target_dpi`.
pub fn render_spread_16bit(
    project: &ZineProject,
    spread_index: usize,
    images: &LoadedImageMap,
    icc_profile: Option<&IccProfile>,
    target_dpi: u32,
    for_screen_preview: bool,
) -> Result<ImageBuffer16, RenderError> {
    render_spread_16bit_with_options(
        project,
        spread_index,
        images,
        icc_profile,
        target_dpi,
        for_screen_preview,
        true,
    )
}

/// Renders a logical editor spread with explicit control over whether text slots are rasterized into the bitmap.
pub fn render_spread_16bit_with_options(
    project: &ZineProject,
    spread_index: usize,
    images: &LoadedImageMap,
    icc_profile: Option<&IccProfile>,
    target_dpi: u32,
    for_screen_preview: bool,
    include_text: bool,
) -> Result<ImageBuffer16, RenderError> {
    let solved = solve_spread_layout(project, spread_index)
        .ok_or(RenderError::InvalidSpreadIndex(spread_index))?;
    let spread = project
        .spreads
        .get(spread_index)
        .ok_or(RenderError::InvalidSpreadIndex(spread_index))?;

    let canvas_space = composite_space(spread_image_spaces(project, spread_index, images));
    let w_px = mm_to_dots(solved.spread_width_mm, target_dpi).max(1) as u32;
    let h_px = mm_to_dots(solved.spread_height_mm, target_dpi).max(1) as u32;
    let mut canvas = ImageBuffer16::new_solid(
        w_px,
        h_px,
        srgb_to_canvas(spread.background_color, canvas_space),
    )?;

    let full_clip = RectMm {
        x_mm: 0.0,
        y_mm: 0.0,
        width_mm: solved.spread_width_mm,
        height_mm: solved.spread_height_mm,
    };

    for solved_slot in &solved.image_rects {
        if let Some(slot) = spread.find_image_slot(solved_slot.slot_id)
            && let Some(asset_id) = slot.asset_id
            && let Some((src_buf, src_space)) = images.get(&asset_id)
        {
            blit_image_slot(
                &mut canvas,
                canvas_space,
                src_buf,
                *src_space,
                slot,
                solved_slot.rect_mm,
                full_clip,
                target_dpi,
            );
        }
    }

    if include_text {
        for solved_text in &solved.text_rects {
            if let Some(tslot) = spread.find_text_slot(solved_text.slot_id)
                && tslot.visible
                && !tslot.text.is_empty()
            {
                draw_text_slot(
                    &mut canvas,
                    canvas_space,
                    tslot,
                    solved_text.rect_mm,
                    full_clip,
                    target_dpi,
                );
            }
        }
    }

    let paper = project
        .print_setup
        .paper_for_sheet(project.is_cover_spread(spread_index));
    apply_color_pipeline(
        &mut canvas,
        canvas_space,
        paper,
        icc_profile,
        project.print_setup.softproof,
        for_screen_preview.then_some(project.print_setup.display_space),
    );

    Ok(canvas)
}

/// Renders one physically imposed sheet side (`SolvedSheetSide`) into a 16-bit RGB buffer at `target_dpi`.
pub fn render_sheet_side_16bit(
    project: &ZineProject,
    sheet: &SolvedSheetSide,
    images: &LoadedImageMap,
    icc_profile: Option<&IccProfile>,
    target_dpi: u32,
    for_screen_preview: bool,
) -> Result<ImageBuffer16, RenderError> {
    let canvas_space = composite_space(
        [sheet.pages.left_page, sheet.pages.right_page]
            .into_iter()
            .filter_map(|page| project.locate_page(page))
            .flat_map(|(spread_index, _)| spread_image_spaces(project, spread_index, images)),
    );
    let w_px = mm_to_dots(sheet.sheet_size_mm.width_mm, target_dpi).max(1) as u32;
    let h_px = mm_to_dots(sheet.sheet_size_mm.height_mm, target_dpi).max(1) as u32;
    // Paper white is (1, 1, 1) in every RGB working space.
    let mut canvas = ImageBuffer16::new_solid(w_px, h_px, Rgb16::WHITE)?;

    // Render left logical page into `left_trim_mm` clipped to `left_clip_mm`
    render_logical_page_onto_sheet(
        &mut canvas,
        canvas_space,
        project,
        sheet.pages.left_page,
        sheet.left_trim_mm,
        sheet.left_clip_mm,
        images,
        target_dpi,
    );

    // Render right logical page into `right_trim_mm` clipped to `right_clip_mm`
    render_logical_page_onto_sheet(
        &mut canvas,
        canvas_space,
        project,
        sheet.pages.right_page,
        sheet.right_trim_mm,
        sheet.right_clip_mm,
        images,
        target_dpi,
    );

    // Draw crop & fold marks in neutral dark gray (hairline ~0.15 mm)
    let mark_color = srgb_to_canvas(Rgb8::new(45, 45, 45), canvas_space);
    for mark in &sheet.marks {
        draw_mark_line_mm(&mut canvas, *mark, mark_color, target_dpi);
    }

    // Apply 16-bit color pipeline (ICC / Softproof / ABW) for cover or inner paper
    let paper = project
        .print_setup
        .paper_for_sheet(sheet.pages.is_cover_sheet);
    apply_color_pipeline(
        &mut canvas,
        canvas_space,
        paper,
        icc_profile,
        project.print_setup.softproof,
        for_screen_preview.then_some(project.print_setup.display_space),
    );

    if sheet.rotate_180 {
        rotate_buffer_180(&mut canvas);
    }

    Ok(canvas)
}

/// Texts printed on one side of the duplex calibration sheet, already translated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalibrationText {
    /// First line, set larger and bold (e.g. "Duplex calibration · side 2 (back)").
    pub heading: String,
    /// Instructions below it, one paragraph each.
    pub lines: Vec<String>,
}

/// One side of the manual duplex calibration sheet.
#[derive(Debug, Clone, Copy)]
pub struct CalibrationSide<'a> {
    pub sheet_size_mm: SizeMm,
    /// `false`: side 1 (front, black); `true`: side 2 (back, dark red).
    pub is_back: bool,
    /// Back side placement from [`lumazine_impose::back_side_placement`]: offset in the back's
    /// reading orientation and 180° rotation for a long-edge flip; ignored on the front.
    pub back_placement: ((f64, f64), bool),
    pub text: &'a CalibrationText,
}

/// Outline stroke of the big side number and the arrow.
const CALIBRATION_OUTLINE_MM: f64 = 0.6;

/// Renders one side of the manual duplex calibration sheet.
///
/// Both sides carry the same five crosshairs with 1 mm ticks (corners and centre); held against
/// the light, the red crosses of the back show how far the back lands from the front. A big
/// outlined side number ("1" / "2") and an outlined arrow to the top edge show at a glance
/// whether the stack was turned the right way: both arrows must point to the same edge. The
/// back is placed exactly like the zine's back sides (offset, then 180° for a long-edge flip),
/// so the offset measured on it is the one the zine needs.
pub fn render_duplex_calibration_sheet_16bit(
    side: CalibrationSide<'_>,
    target_dpi: u32,
) -> Result<ImageBuffer16, RenderError> {
    let size = side.sheet_size_mm;
    let (w, h) = (size.width_mm, size.height_mm);
    let w_px = mm_to_dots(w, target_dpi).max(1) as u32;
    let h_px = mm_to_dots(h, target_dpi).max(1) as u32;
    let mut canvas = ImageBuffer16::new_solid(w_px, h_px, Rgb16::WHITE)?;

    let ((dx, dy), rotate_180) = if side.is_back {
        side.back_placement
    } else {
        ((0.0, 0.0), false)
    };
    let color = if side.is_back {
        Rgb8::new(240, 0, 0).to_rgb16() // clear red on the back (magenta + yellow, no black): tells the sides apart
    } else {
        Rgb8::new(20, 20, 20).to_rgb16()
    };

    // Crosshairs ±8 mm with 1 mm ticks, 20 mm from the corners and in the centre.
    let inset = 20.0;
    let targets = [
        (inset, inset),
        (w - inset, inset),
        (inset, h - inset),
        (w - inset, h - inset),
        (w * 0.5, h * 0.5),
    ];
    for (tx, ty) in targets {
        let (tx, ty) = (tx + dx, ty + dy);
        let line = |canvas: &mut ImageBuffer16, x0, y0, x1, y1| {
            draw_mark_line_mm(
                canvas,
                MarkLineMm {
                    x0_mm: x0,
                    y0_mm: y0,
                    x1_mm: x1,
                    y1_mm: y1,
                    is_fold_mark: false,
                },
                color,
                target_dpi,
            );
        };
        line(&mut canvas, tx - 8.0, ty, tx + 8.0, ty);
        line(&mut canvas, tx, ty - 8.0, tx, ty + 8.0);
        for step in -5i32..=5 {
            if step == 0 {
                continue;
            }
            let tick = if step % 5 == 0 { 2.5 } else { 1.2 };
            let f = f64::from(step);
            line(&mut canvas, tx + f, ty - tick, tx + f, ty + tick);
            line(&mut canvas, tx - tick, ty + f, tx + tick, ty + f);
        }
    }

    // Arrow to the top edge on the vertical centre line, between the top edge and the centre
    // cross: on the centre line it stays there however the sheet is turned.
    let cx = w * 0.5 + dx;
    let tip_y = 10.0 + dy;
    let base_y = h * 0.5 - 14.0 + dy;
    let head = 18.0_f64.min((base_y - tip_y) * 0.6);
    if head > 4.0 {
        let half_head = head * 0.65;
        let half_shaft = head * 0.22;
        let neck = tip_y + head;
        let outline = [
            (cx, tip_y),
            (cx + half_head, neck),
            (cx + half_shaft, neck),
            (cx + half_shaft, base_y),
            (cx - half_shaft, base_y),
            (cx - half_shaft, neck),
            (cx - half_head, neck),
            (cx, tip_y),
        ];
        for pair in outline.windows(2) {
            stroke_segment_mm(
                &mut canvas,
                pair[0],
                pair[1],
                CALIBRATION_OUTLINE_MM,
                color,
                target_dpi,
            );
        }
    }

    // Landscape: big outlined side number left of the centre, instructions right of it.
    // Portrait: the number in the upper half left of the arrow, instructions below the centre.
    let portrait = h > w;
    let number_box = if portrait {
        RectMm {
            x_mm: 30.0 + dx,
            y_mm: 28.0 + dy,
            width_mm: (w * 0.5 - 16.0 - 30.0).max(1.0),
            height_mm: (h * 0.5 - 14.0 - 28.0).max(1.0),
        }
    } else {
        RectMm {
            x_mm: 30.0 + dx,
            y_mm: 28.0 + dy,
            width_mm: (w * 0.5 - 16.0 - 30.0).max(1.0),
            height_mm: (h - 56.0).max(1.0),
        }
    };
    let number_style = TextStyle {
        weight: 700,
        horizontal: AxisAlign::Center,
        vertical: AxisAlign::Center,
        line_spacing: 1.0,
        ..TextStyle::default()
    };
    let number = if side.is_back { "2" } else { "1" };
    draw_outlined_text(
        &mut canvas,
        number,
        &number_style,
        number_box,
        CALIBRATION_OUTLINE_MM,
        color,
        target_dpi,
    );

    let (text_x, text_w, text_top) = if portrait {
        (30.0 + dx, (w - 60.0).max(1.0), h * 0.5 + 16.0 + dy)
    } else {
        (
            w * 0.5 + 16.0 + dx,
            (w - 30.0 - (w * 0.5 + 16.0)).max(1.0),
            30.0 + dy,
        )
    };
    let heading_style = TextStyle {
        size_pt: 12.0,
        weight: 700,
        ..TextStyle::default()
    };
    let body_style = TextStyle {
        size_pt: 9.0,
        paragraph_spacing: 0.5,
        ..TextStyle::default()
    };
    let (_, heading_h) = lumaprint_text::measure(&side.text.heading, &heading_style, text_w as f32);
    let mut y = text_top;
    draw_plain_text(
        &mut canvas,
        &side.text.heading,
        &heading_style,
        RectMm {
            x_mm: text_x,
            y_mm: y,
            width_mm: text_w,
            height_mm: f64::from(heading_h) + 1.0,
        },
        color,
        target_dpi,
    );
    y += f64::from(heading_h) + 4.0;
    draw_plain_text(
        &mut canvas,
        &side.text.lines.join("\n"),
        &body_style,
        RectMm {
            x_mm: text_x,
            y_mm: y,
            width_mm: text_w,
            height_mm: (h - 28.0 + dy - y).max(1.0),
        },
        color,
        target_dpi,
    );

    if rotate_180 {
        rotate_buffer_180(&mut canvas);
    }
    Ok(canvas)
}

/// The buffer turned 90° clockwise: the left edge becomes the top edge. LumaZine turns a sheet
/// into the orientation of the printer's page itself, so it knows where everything lands
/// (instead of leaving the turn to the CUPS filter).
pub fn rotate_buffer_90_cw(buf: &ImageBuffer16) -> Result<ImageBuffer16, RenderError> {
    let (w, h) = (buf.width as usize, buf.height as usize);
    let mut out = ImageBuffer16::new_solid(buf.height, buf.width, Rgb16::WHITE)?;
    for y in 0..h {
        for x in 0..w {
            // (x, y) → (h - 1 - y, x) in the turned buffer, which is h wide.
            let src = (y * w + x) * 3;
            let dst = (x * h + (h - 1 - y)) * 3;
            out.data[dst..dst + 3].copy_from_slice(&buf.data[src..src + 3]);
        }
    }
    Ok(out)
}

/// Draws a straight line of `width_mm` between two points (any direction).
fn stroke_segment_mm(
    canvas: &mut ImageBuffer16,
    from: (f64, f64),
    to: (f64, f64),
    width_mm: f64,
    color: Rgb16,
    dpi: u32,
) {
    let px_per_mm = f64::from(dpi) / MM_PER_INCH;
    let (x0, y0) = (from.0 * px_per_mm, from.1 * px_per_mm);
    let (x1, y1) = (to.0 * px_per_mm, to.1 * px_per_mm);
    let half = (width_mm * px_per_mm * 0.5).max(0.5);
    let (vx, vy) = (x1 - x0, y1 - y0);
    let len2 = (vx * vx + vy * vy).max(1e-9);
    let min_x = (x0.min(x1) - half).floor().max(0.0) as i64;
    let max_x = (x0.max(x1) + half)
        .ceil()
        .min(f64::from(canvas.width) - 1.0) as i64;
    let min_y = (y0.min(y1) - half).floor().max(0.0) as i64;
    let max_y = (y0.max(y1) + half)
        .ceil()
        .min(f64::from(canvas.height) - 1.0) as i64;
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let (cx, cy) = (px as f64 + 0.5, py as f64 + 0.5);
            let t = (((cx - x0) * vx + (cy - y0) * vy) / len2).clamp(0.0, 1.0);
            let (ex, ey) = (cx - (x0 + t * vx), cy - (y0 + t * vy));
            if ex * ex + ey * ey <= half * half {
                canvas.set_pixel(px as u32, py as u32, color);
            }
        }
    }
}

/// Text in `rect_mm` blended onto the canvas in `color` (anti-aliased).
fn draw_plain_text(
    canvas: &mut ImageBuffer16,
    text: &str,
    style: &TextStyle,
    rect_mm: RectMm,
    color: Rgb16,
    dpi: u32,
) {
    let x0 = mm_to_dots(rect_mm.x_mm, dpi);
    let y0 = mm_to_dots(rect_mm.y_mm, dpi);
    let px_per_mm = (f64::from(dpi) / MM_PER_INCH) as f32;
    let size_mm = (rect_mm.width_mm as f32, rect_mm.height_mm as f32);
    lumaprint_text::rasterize(text, style, size_mm, px_per_mm, |x, y, alpha| {
        let (px, py) = (x0 + x, y0 + y);
        if px < 0 || py < 0 {
            return;
        }
        if let Some(bg) = canvas.get_pixel(px as u32, py as u32) {
            let inv = 1.0 - alpha;
            let blend = |i: u16, b: u16| (f32::from(i) * alpha + f32::from(b) * inv).round() as u16;
            canvas.set_pixel(
                px as u32,
                py as u32,
                Rgb16::new(
                    blend(color.r, bg.r),
                    blend(color.g, bg.g),
                    blend(color.b, bg.b),
                ),
            );
        }
    });
}

/// Text as large as fits in `rect_mm`, drawn only as an outline `stroke_mm` wide (the glyph
/// shapes minus their inside shrunk by the stroke): big, but little ink and the crosses stay
/// visible through it.
fn draw_outlined_text(
    canvas: &mut ImageBuffer16,
    text: &str,
    style: &TextStyle,
    rect_mm: RectMm,
    stroke_mm: f64,
    color: Rgb16,
    dpi: u32,
) {
    let px_per_mm = f64::from(dpi) / MM_PER_INCH;
    let size_mm = (rect_mm.width_mm as f32, rect_mm.height_mm as f32);
    let mut style = style.clone();
    style.size_pt = lumaprint_text::fit_font_size(text, &style, size_mm);
    let w = (rect_mm.width_mm * px_per_mm).ceil().max(1.0) as usize;
    let h = (rect_mm.height_mm * px_per_mm).ceil().max(1.0) as usize;
    let mut mask = vec![false; w * h];
    lumaprint_text::rasterize(text, &style, size_mm, px_per_mm as f32, |x, y, alpha| {
        if alpha >= 0.5 && (x as usize) < w && (y as usize) < h {
            mask[y as usize * w + x as usize] = true;
        }
    });
    let radius = (stroke_mm * px_per_mm).round().max(1.0) as usize;
    let inside = erode(&erode(&mask, w, h, radius, true), w, h, radius, false);
    let x0 = mm_to_dots(rect_mm.x_mm, dpi);
    let y0 = mm_to_dots(rect_mm.y_mm, dpi);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask[i] && !inside[i] {
                let (px, py) = (x0 + x as i32, y0 + y as i32);
                if px >= 0 && py >= 0 && (px as u32) < canvas.width && (py as u32) < canvas.height {
                    canvas.set_pixel(px as u32, py as u32, color);
                }
            }
        }
    }
}

/// Erodes a `w × h` mask along one axis: a pixel stays set when all pixels within `radius`
/// along rows (`horizontal`) or columns are set (outside the mask counts as unset). Two passes
/// make a square erosion; a running count keeps it linear in the mask size.
fn erode(mask: &[bool], w: usize, h: usize, radius: usize, horizontal: bool) -> Vec<bool> {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| {
        if horizontal {
            line * w + i
        } else {
            i * w + line
        }
    };
    let window = 2 * radius + 1;
    let mut out = vec![false; mask.len()];
    for line in 0..lines {
        // prefix[i] = set pixels among the first i of the line
        let mut prefix = vec![0_usize; len + 1];
        for i in 0..len {
            prefix[i + 1] = prefix[i] + usize::from(mask[at(line, i)]);
        }
        for i in 0..len {
            if i < radius || i + radius >= len {
                continue;
            }
            let count = prefix[i + radius + 1] - prefix[i - radius];
            out[at(line, i)] = count == window;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn render_logical_page_onto_sheet(
    canvas: &mut ImageBuffer16,
    canvas_space: WorkingColorSpace,
    project: &ZineProject,
    page_number: usize,
    target_trim_mm: RectMm,
    clip_mm: RectMm,
    images: &LoadedImageMap,
    target_dpi: u32,
) {
    let Some((spread_index, is_right_in_spread)) = project.locate_page(page_number) else {
        return;
    };
    let Some(spread) = project.spreads.get(spread_index) else {
        return;
    };
    let Some(solved) = solve_spread_layout(project, spread_index) else {
        return;
    };

    // Fill page background inside clip rect if non-white
    if spread.background_color != Rgb8::WHITE {
        fill_rect_mm(
            canvas,
            clip_mm,
            srgb_to_canvas(spread.background_color, canvas_space),
            target_dpi,
        );
    }

    // Offset to translate spread-local coordinates into sheet-local coordinates for this page half.
    let spread_page_x0 = if is_right_in_spread {
        project.geometry.trim_size.width_mm
    } else {
        0.0
    };
    let shift_x = target_trim_mm.x_mm - spread_page_x0;
    let shift_y = target_trim_mm.y_mm;

    for solved_slot in &solved.image_rects {
        let sheet_rect = RectMm {
            x_mm: solved_slot.rect_mm.x_mm + shift_x,
            y_mm: solved_slot.rect_mm.y_mm + shift_y,
            width_mm: solved_slot.rect_mm.width_mm,
            height_mm: solved_slot.rect_mm.height_mm,
        };
        if !rects_intersect(sheet_rect, clip_mm) {
            continue;
        }
        if let Some(slot) = spread.find_image_slot(solved_slot.slot_id)
            && let Some(asset_id) = slot.asset_id
            && let Some((src_buf, src_space)) = images.get(&asset_id)
        {
            blit_image_slot(
                canvas,
                canvas_space,
                src_buf,
                *src_space,
                slot,
                sheet_rect,
                clip_mm,
                target_dpi,
            );
        }
    }

    for solved_text in &solved.text_rects {
        let sheet_rect = RectMm {
            x_mm: solved_text.rect_mm.x_mm + shift_x,
            y_mm: solved_text.rect_mm.y_mm + shift_y,
            width_mm: solved_text.rect_mm.width_mm,
            height_mm: solved_text.rect_mm.height_mm,
        };
        if !rects_intersect(sheet_rect, clip_mm) {
            continue;
        }
        if let Some(tslot) = spread.find_text_slot(solved_text.slot_id)
            && tslot.visible
            && !tslot.text.is_empty()
        {
            draw_text_slot(canvas, canvas_space, tslot, sheet_rect, clip_mm, target_dpi);
        }
    }
}

fn rects_intersect(a: RectMm, b: RectMm) -> bool {
    a.x_mm < b.x_mm + b.width_mm
        && a.x_mm + a.width_mm > b.x_mm
        && a.y_mm < b.y_mm + b.height_mm
        && a.y_mm + a.height_mm > b.y_mm
}

fn fill_rect_mm(canvas: &mut ImageBuffer16, rect: RectMm, color: Rgb16, dpi: u32) {
    let x0 = mm_to_dots(rect.x_mm, dpi).clamp(0, canvas.width as i32) as u32;
    let y0 = mm_to_dots(rect.y_mm, dpi).clamp(0, canvas.height as i32) as u32;
    let x1 = mm_to_dots(rect.x_mm + rect.width_mm, dpi).clamp(0, canvas.width as i32) as u32;
    let y1 = mm_to_dots(rect.y_mm + rect.height_mm, dpi).clamp(0, canvas.height as i32) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            canvas.set_pixel(x, y, color);
        }
    }
}

/// Blits an `ImageSlot` into `canvas` using Lanczos3 resampling (parallelized over destination rows),
/// honoring `fit`, `pan_x`, `pan_y`, `zoom`, `rotation_quarter_turns`, and `clip_mm`.
#[allow(clippy::too_many_arguments)]
fn blit_image_slot(
    canvas: &mut ImageBuffer16,
    canvas_space: WorkingColorSpace,
    src: &ImageBuffer16,
    src_space: WorkingColorSpace,
    slot: &ImageSlot,
    dst_rect_mm: RectMm,
    clip_mm: RectMm,
    dpi: u32,
) {
    let rot = slot.rotation_quarter_turns % 4;
    let (eff_src_w, eff_src_h) = if rot % 2 == 1 {
        (f64::from(src.height), f64::from(src.width))
    } else {
        (f64::from(src.width), f64::from(src.height))
    };

    // Same Fit / Fill / zoom / pan placement as LumaPrint (`lumaprint_geom::placement`).
    let placement = place_image_in_frame(
        dst_rect_mm,
        eff_src_w / eff_src_h.max(1.0),
        slot.fit == ImageFit::Fill,
        f64::from(slot.zoom),
        (f64::from(slot.pan_x), f64::from(slot.pan_y)),
        slot.align,
    );
    let draw = placement.draw_rect;
    let [u0, v0, uw, vh] = placement.uv;

    let dst_x0 = mm_to_dots(draw.x_mm, dpi);
    let dst_y0 = mm_to_dots(draw.y_mm, dpi);
    let dst_x1 = mm_to_dots(draw.x_mm + draw.width_mm, dpi);
    let dst_y1 = mm_to_dots(draw.y_mm + draw.height_mm, dpi);
    let dst_w = f64::from((dst_x1 - dst_x0).max(1));
    let dst_h = f64::from((dst_y1 - dst_y0).max(1));

    let clip_x0 = mm_to_dots(clip_mm.x_mm, dpi).clamp(0, canvas.width as i32);
    let clip_y0 = mm_to_dots(clip_mm.y_mm, dpi).clamp(0, canvas.height as i32);
    let clip_x1 = mm_to_dots(clip_mm.x_mm + clip_mm.width_mm, dpi).clamp(0, canvas.width as i32);
    let clip_y1 = mm_to_dots(clip_mm.y_mm + clip_mm.height_mm, dpi).clamp(0, canvas.height as i32);

    let rx0 = dst_x0.max(clip_x0);
    let ry0 = dst_y0.max(clip_y0);
    let rx1 = dst_x1.min(clip_x1);
    let ry1 = dst_y1.min(clip_y1);
    if rx0 >= rx1 || ry0 >= ry1 {
        return;
    }

    // Destination pixels per source pixel and the source position of the draw rect's origin.
    let scale_x = dst_w / (uw * eff_src_w).max(1e-6);
    let scale_y = dst_h / (vh * eff_src_h).max(1e-6);
    let src_origin_x = u0 * eff_src_w;
    let src_origin_y = v0 * eff_src_h;

    let canvas_w = canvas.width as usize;
    let row_stride = canvas_w * 3;
    let use_lanczos = dpi >= 200;

    let flip_h = slot.flip_horizontal;
    let flip_v = slot.flip_vertical;

    let rows_slice = &mut canvas.data[(ry0 as usize) * row_stride..(ry1 as usize) * row_stride];
    rows_slice
        .par_chunks_exact_mut(row_stride)
        .enumerate()
        .for_each(|(row_off, row_data)| {
            let y = ry0 + row_off as i32;
            let sy_raw = src_origin_y + (f64::from(y - dst_y0) + 0.5) / scale_y - 0.5;
            if sy_raw < -0.5 || sy_raw > eff_src_h - 0.5 {
                return;
            }
            let sy_rot = if flip_v {
                (eff_src_h - 1.0) - sy_raw
            } else {
                sy_raw
            };
            for x in rx0..rx1 {
                let sx_raw = src_origin_x + (f64::from(x - dst_x0) + 0.5) / scale_x - 0.5;
                if sx_raw < -0.5 || sx_raw > eff_src_w - 0.5 {
                    continue;
                }
                let sx_rot = if flip_h {
                    (eff_src_w - 1.0) - sx_raw
                } else {
                    sx_raw
                };
                let (sx, sy) = unrotate_coords(sx_rot, sy_rot, src.width, src.height, rot);
                let px = if use_lanczos {
                    sample_lanczos3(src, sx, sy)
                } else {
                    sample_bilinear(src, sx, sy)
                };
                let out_px = src_space.convert_pixel_to(px, canvas_space);
                let idx = (x as usize) * 3;
                if let Some(dst_px) = row_data.get_mut(idx..idx + 3) {
                    dst_px[0] = out_px.r;
                    dst_px[1] = out_px.g;
                    dst_px[2] = out_px.b;
                }
            }
        });
}

fn unrotate_coords(x: f64, y: f64, orig_w: u32, orig_h: u32, rot: u8) -> (f64, f64) {
    let wf = f64::from(orig_w.saturating_sub(1));
    let hf = f64::from(orig_h.saturating_sub(1));
    match rot % 4 {
        1 => (y, hf - x),
        2 => (wf - x, hf - y),
        3 => (wf - y, x),
        _ => (x, y),
    }
}

fn sample_bilinear(src: &ImageBuffer16, x: f64, y: f64) -> Rgb16 {
    let max_x = src.width.saturating_sub(1) as i32;
    let max_y = src.height.saturating_sub(1) as i32;
    let x0 = (x.floor() as i32).clamp(0, max_x);
    let y0 = (y.floor() as i32).clamp(0, max_y);
    let x1 = (x0 + 1).clamp(0, max_x);
    let y1 = (y0 + 1).clamp(0, max_y);
    let fx = (x - f64::from(x0)).clamp(0.0, 1.0);
    let fy = (y - f64::from(y0)).clamp(0.0, 1.0);

    let p00 = src.get_pixel(x0 as u32, y0 as u32).unwrap_or(Rgb16::WHITE);
    let p10 = src.get_pixel(x1 as u32, y0 as u32).unwrap_or(Rgb16::WHITE);
    let p01 = src.get_pixel(x0 as u32, y1 as u32).unwrap_or(Rgb16::WHITE);
    let p11 = src.get_pixel(x1 as u32, y1 as u32).unwrap_or(Rgb16::WHITE);

    let lerp = |a: u16, b: u16, c: u16, d: u16| -> u16 {
        let top = f64::from(a) * (1.0 - fx) + f64::from(b) * fx;
        let bot = f64::from(c) * (1.0 - fx) + f64::from(d) * fx;
        (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 65535.0) as u16
    };

    Rgb16::new(
        lerp(p00.r, p10.r, p01.r, p11.r),
        lerp(p00.g, p10.g, p01.g, p11.g),
        lerp(p00.b, p10.b, p01.b, p11.b),
    )
}

fn lanczos3_weight(x: f64) -> f64 {
    let ax = x.abs();
    if ax < 1e-8 {
        return 1.0;
    }
    if ax >= 3.0 {
        return 0.0;
    }
    let pi_x = std::f64::consts::PI * ax;
    let pi_x3 = pi_x / 3.0;
    (pi_x.sin() / pi_x) * (pi_x3.sin() / pi_x3)
}

fn sample_lanczos3(src: &ImageBuffer16, x: f64, y: f64) -> Rgb16 {
    let max_x = src.width.saturating_sub(1) as i32;
    let max_y = src.height.saturating_sub(1) as i32;
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;

    let mut wx = [0.0f64; 6];
    let mut wy = [0.0f64; 6];
    for i in 0..6 {
        let d = (i as i32) - 2;
        wx[i] = lanczos3_weight(x - f64::from(ix + d));
        wy[i] = lanczos3_weight(y - f64::from(iy + d));
    }

    let mut r_sum = 0.0f64;
    let mut g_sum = 0.0f64;
    let mut b_sum = 0.0f64;
    let mut w_sum = 0.0f64;

    for (j, &ky) in wy.iter().enumerate() {
        let sy = (iy + (j as i32) - 2).clamp(0, max_y) as u32;
        if ky.abs() < 1e-9 {
            continue;
        }
        for (i, &kx) in wx.iter().enumerate() {
            let w = kx * ky;
            if w.abs() < 1e-9 {
                continue;
            }
            let sx = (ix + (i as i32) - 2).clamp(0, max_x) as u32;
            if let Some(p) = src.get_pixel(sx, sy) {
                r_sum += f64::from(p.r) * w;
                g_sum += f64::from(p.g) * w;
                b_sum += f64::from(p.b) * w;
                w_sum += w;
            }
        }
    }

    if w_sum.abs() < 1e-9 {
        return sample_bilinear(src, x, y);
    }
    Rgb16::new(
        (r_sum / w_sum).round().clamp(0.0, 65535.0) as u16,
        (g_sum / w_sum).round().clamp(0.0, 65535.0) as u16,
        (b_sum / w_sum).round().clamp(0.0, 65535.0) as u16,
    )
}

/// Draws a hairline crop or fold mark (`~0.15 mm` stroke width, at least 1 px).
fn draw_mark_line_mm(canvas: &mut ImageBuffer16, mark: MarkLineMm, color: Rgb16, dpi: u32) {
    let x0 = mm_to_dots(mark.x0_mm, dpi);
    let y0 = mm_to_dots(mark.y0_mm, dpi);
    let x1 = mm_to_dots(mark.x1_mm, dpi);
    let y1 = mm_to_dots(mark.y1_mm, dpi);
    let stroke_px = ((0.15 / MM_PER_INCH) * f64::from(dpi)).round().max(1.0) as i32;
    let half = stroke_px / 2;

    if (y0 - y1).abs() <= (x0 - x1).abs() {
        // Horizontal line
        let sx = x0.min(x1).max(0);
        let ex = x0.max(x1).min(canvas.width.saturating_sub(1) as i32);
        for dy in -half..=half {
            let py = y0 + dy;
            if py >= 0 && (py as u32) < canvas.height {
                for px in sx..=ex {
                    canvas.set_pixel(px as u32, py as u32, color);
                }
            }
        }
    } else {
        // Vertical line
        let sy = y0.min(y1).max(0);
        let ey = y0.max(y1).min(canvas.height.saturating_sub(1) as i32);
        for dx in -half..=half {
            let px = x0 + dx;
            if px >= 0 && (px as u32) < canvas.width {
                for py in sy..=ey {
                    canvas.set_pixel(px as u32, py as u32, color);
                }
            }
        }
    }
}

/// Text style of a text slot in a frame of `size_mm` for `lumaprint-text` (also used by the
/// editor canvas, so the screen shows the printed line breaks). With *fit to frame* the font
/// size is the largest at which the text fits.
#[must_use]
pub fn text_style(slot: &TextSlot, size_mm: (f32, f32)) -> TextStyle {
    let mut style = TextStyle {
        family: slot.font_family.clone(),
        weight: slot.font_weight,
        italic: slot.italic,
        stretch: slot.font_stretch,
        size_pt: slot.font_size_pt,
        horizontal: match slot.align {
            TextAlign::Left => AxisAlign::Start,
            TextAlign::Center => AxisAlign::Center,
            TextAlign::Right => AxisAlign::End,
        },
        vertical: slot.v_align,
        line_spacing: slot.line_spacing,
        paragraph_spacing: slot.paragraph_spacing,
    };
    if slot.auto_fit {
        style.size_pt = lumaprint_text::fit_font_size(&slot.text, &style, size_mm);
    }
    style
}

/// Rasterizes a text slot onto the 16-bit canvas with anti-aliased alpha blending.
fn draw_text_slot(
    canvas: &mut ImageBuffer16,
    canvas_space: WorkingColorSpace,
    slot: &TextSlot,
    rect_mm: RectMm,
    clip_mm: RectMm,
    dpi: u32,
) {
    let x0 = mm_to_dots(rect_mm.x_mm, dpi);
    let y0 = mm_to_dots(rect_mm.y_mm, dpi);
    let clip_x0 = mm_to_dots(clip_mm.x_mm, dpi).clamp(0, canvas.width as i32);
    let clip_y0 = mm_to_dots(clip_mm.y_mm, dpi).clamp(0, canvas.height as i32);
    let clip_x1 = mm_to_dots(clip_mm.x_mm + clip_mm.width_mm, dpi).clamp(0, canvas.width as i32);
    let clip_y1 = mm_to_dots(clip_mm.y_mm + clip_mm.height_mm, dpi).clamp(0, canvas.height as i32);
    let ink = srgb_to_canvas(slot.color, canvas_space);
    let px_per_mm = (f64::from(dpi) / MM_PER_INCH) as f32;
    let size_mm = (rect_mm.width_mm as f32, rect_mm.height_mm as f32);
    lumaprint_text::rasterize(
        &slot.text,
        &text_style(slot, size_mm),
        size_mm,
        px_per_mm,
        |x, y, alpha| {
            let (px, py) = (x0 + x, y0 + y);
            if px < clip_x0 || px >= clip_x1 || py < clip_y0 || py >= clip_y1 {
                return;
            }
            if let Some(bg) = canvas.get_pixel(px as u32, py as u32) {
                let inv = 1.0 - alpha;
                let blend =
                    |i: u16, b: u16| (f32::from(i) * alpha + f32::from(b) * inv).round() as u16;
                canvas.set_pixel(
                    px as u32,
                    py as u32,
                    Rgb16::new(blend(ink.r, bg.r), blend(ink.g, bg.g), blend(ink.b, bg.b)),
                );
            }
        },
    );
}

/// Working space a page is composited in: the narrowest space that holds every photo on it.
///
/// Only sRGB photos keep the page in sRGB (no conversion cost); a single wide-gamut space
/// (e.g. Adobe RGB) is used as is; a mix of non-nested wide spaces (Adobe RGB + Display P3)
/// or any ProPhoto photo falls back to ProPhoto RGB, which encloses them all. Compositing in
/// sRGB would clip saturated colors before the printer profile ever sees them.
fn composite_space(spaces: impl IntoIterator<Item = WorkingColorSpace>) -> WorkingColorSpace {
    let mut wide: Option<WorkingColorSpace> = None;
    for space in spaces {
        match (space, wide) {
            (WorkingColorSpace::Srgb, _) => {}
            (WorkingColorSpace::ProPhotoRgb, _) => return WorkingColorSpace::ProPhotoRgb,
            (s, None) => wide = Some(s),
            (s, Some(w)) if s == w => {}
            (_, Some(_)) => return WorkingColorSpace::ProPhotoRgb,
        }
    }
    wide.unwrap_or(WorkingColorSpace::Srgb)
}

/// Color spaces of the loaded photos placed in `spread_index`.
fn spread_image_spaces<'a>(
    project: &'a ZineProject,
    spread_index: usize,
    images: &'a LoadedImageMap,
) -> impl Iterator<Item = WorkingColorSpace> + 'a {
    project
        .spreads
        .get(spread_index)
        .into_iter()
        .flat_map(|spread| spread.image_slots.iter())
        .filter_map(|slot| slot.asset_id)
        .filter_map(|id| images.get(&id).map(|(_, space)| *space))
}

/// UI colors (backgrounds, text, marks) are picked as sRGB; encodes one in the page's space.
fn srgb_to_canvas(color: Rgb8, canvas_space: WorkingColorSpace) -> Rgb16 {
    WorkingColorSpace::Srgb.convert_pixel_to(color.to_rgb16(), canvas_space)
}

/// Applies ABW toning or the paper ICC transform to a canvas encoded in `canvas_space`.
///
/// `screen_display_space = Some(space)` renders a screen preview encoded in the monitor's
/// color space (softproofed when enabled); `None` renders printer output. Without an ICC
/// profile the printer driver manages color and expects sRGB.
fn apply_color_pipeline(
    canvas: &mut ImageBuffer16,
    canvas_space: WorkingColorSpace,
    paper: &PaperProfile,
    icc_profile: Option<&IccProfile>,
    softproof: lumaprint_cms::SoftproofConfig,
    screen_display_space: Option<WorkingColorSpace>,
) {
    if let Some(ref abw) = paper.abw {
        // ABW toning uses Rec.709 (sRGB) luminance weights and the driver expects sRGB input.
        canvas_space.convert_buffer_to(canvas, WorkingColorSpace::Srgb);
        abw.apply_to_buffer(canvas);
        if let Some(display) = screen_display_space {
            WorkingColorSpace::Srgb.convert_buffer_to(canvas, display);
        }
        return;
    }
    match (icc_profile, screen_display_space) {
        (Some(prof), Some(display)) if softproof.enabled => prof.apply_softproof_to_display(
            canvas_space,
            display,
            canvas,
            paper.rendering_intent,
            paper.black_point_compensation,
            softproof,
        ),
        (_, Some(display)) => canvas_space.convert_buffer_to(canvas, display),
        (Some(prof), None) => prof.transform_buffer_in_place(
            canvas_space,
            canvas,
            paper.rendering_intent,
            paper.black_point_compensation,
        ),
        (None, None) => canvas_space.convert_buffer_to(canvas, WorkingColorSpace::Srgb),
    }
}

fn rotate_buffer_180(buf: &mut ImageBuffer16) {
    let pixel_count = (buf.width as usize) * (buf.height as usize);
    for i in 0..(pixel_count / 2) {
        let j = pixel_count - 1 - i;
        let a = i * 3;
        let b = j * 3;
        buf.data.swap(a, b);
        buf.data.swap(a + 1, b + 1);
        buf.data.swap(a + 2, b + 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumazine_doc::{ZineGeometry, ZineProject};
    use lumazine_grid::{BuiltinTemplate, PageSide, apply_page_template};
    use lumazine_impose::{impose_saddle_stitch, solve_sheet_side};

    #[test]
    fn screen_preview_is_encoded_in_display_space_but_print_output_is_not() {
        let mut canvas = ImageBuffer16::new_solid(4, 4, Rgb16::new(0, 65535, 0)).expect("buf");
        let paper = PaperProfile::default();
        let proof = lumaprint_cms::SoftproofConfig::default();

        let mut print = canvas.clone();
        apply_color_pipeline(
            &mut print,
            WorkingColorSpace::Srgb,
            &paper,
            None,
            proof,
            None,
        );
        assert_eq!(print.get_pixel(0, 0), Some(Rgb16::new(0, 65535, 0)));

        apply_color_pipeline(
            &mut canvas,
            WorkingColorSpace::Srgb,
            &paper,
            None,
            proof,
            Some(WorkingColorSpace::DisplayP3),
        );
        let px = canvas.get_pixel(0, 0).expect("pixel");
        // sRGB green sits inside Display P3, so it is encoded less saturated there.
        assert!(px.g < 65535 && px.r > 0);
    }

    #[test]
    fn composite_space_is_narrowest_space_enclosing_all_photos() {
        use WorkingColorSpace::{AdobeRgb1998, DisplayP3, ProPhotoRgb, Srgb};
        assert_eq!(composite_space([]), Srgb);
        assert_eq!(composite_space([Srgb, Srgb]), Srgb);
        assert_eq!(
            composite_space([Srgb, AdobeRgb1998, AdobeRgb1998]),
            AdobeRgb1998
        );
        assert_eq!(composite_space([DisplayP3, Srgb]), DisplayP3);
        assert_eq!(composite_space([AdobeRgb1998, DisplayP3]), ProPhotoRgb);
        assert_eq!(composite_space([Srgb, ProPhotoRgb]), ProPhotoRgb);
    }

    #[test]
    fn adobe_rgb_photo_is_not_clipped_to_srgb_before_output() {
        let mut proj = ZineProject::new("Gamut Test", ZineGeometry::default(), 8).expect("valid");
        apply_page_template(
            &mut proj,
            0,
            PageSide::Right,
            BuiltinTemplate::CoverClassicTitle,
        )
        .expect("cover");
        let asset_id = proj.photo_pool.add_asset(
            std::path::PathBuf::from("green.tif"),
            64,
            64,
            WorkingColorSpace::AdobeRgb1998,
            String::from("Adobe RGB (1998)"),
        );
        proj.spreads[0].image_slots[0].asset_id = Some(asset_id);
        // Pure Adobe RGB green lies far outside sRGB.
        let green = Rgb16::new(0, 65535, 0);
        let mut images = LoadedImageMap::new();
        images.insert(
            asset_id,
            (
                ImageBuffer16::new_solid(64, 64, green).expect("solid"),
                WorkingColorSpace::AdobeRgb1998,
            ),
        );

        let dpi = 50;
        let solved = solve_spread_layout(&proj, 0).expect("layout");
        let rect = solved.image_rects[0].rect_mm;
        let cx = mm_to_dots(rect.x_mm + rect.width_mm * 0.5, dpi) as u32;
        let cy = mm_to_dots(rect.y_mm + rect.height_mm * 0.5, dpi) as u32;

        // An Adobe RGB monitor must show the photo's own values (sRGB compositing would clip).
        proj.print_setup.display_space = WorkingColorSpace::AdobeRgb1998;
        let preview = render_spread_16bit(&proj, 0, &images, None, dpi, true).expect("preview");
        let px = preview.get_pixel(cx, cy).expect("pixel");
        assert!(px.r < 300 && px.g > 65200 && px.b < 300, "{px:?}");

        // Without a paper profile the driver gets sRGB, i.e. the color clipped only at the end.
        let print = render_spread_16bit(&proj, 0, &images, None, dpi, false).expect("print");
        let expected =
            WorkingColorSpace::AdobeRgb1998.convert_pixel_to(green, WorkingColorSpace::Srgb);
        assert_eq!(print.get_pixel(cx, cy), Some(expected));
    }

    #[test]
    fn fill_pan_shows_the_matching_edge_of_a_wide_photo() {
        let mut proj = ZineProject::new("Pan Test", ZineGeometry::default(), 8).expect("valid");
        apply_page_template(
            &mut proj,
            0,
            PageSide::Right,
            BuiltinTemplate::CoverClassicTitle,
        )
        .expect("cover");
        let asset_id = proj.photo_pool.add_asset(
            std::path::PathBuf::from("wide.png"),
            400,
            100,
            WorkingColorSpace::Srgb,
            String::from("sRGB"),
        );
        // 4:1 photo: left half red, right half blue.
        let mut wide = ImageBuffer16::new_solid(400, 100, Rgb16::new(65535, 0, 0)).expect("buf");
        for y in 0..100 {
            for x in 200..400 {
                wide.set_pixel(x, y, Rgb16::new(0, 0, 65535));
            }
        }
        let mut images = LoadedImageMap::new();
        images.insert(asset_id, (wide, WorkingColorSpace::Srgb));

        let slot = &mut proj.spreads[0].image_slots[0];
        slot.asset_id = Some(asset_id);
        slot.fit = ImageFit::Fill;
        slot.zoom = 1.0;

        let dpi = 50;
        let solved = solve_spread_layout(&proj, 0).expect("layout");
        let rect = solved.image_rects[0].rect_mm;
        assert!(
            rect.width_mm / rect.height_mm <= 2.0,
            "frame must be narrower than 2:1"
        );
        let cx = mm_to_dots(rect.x_mm + rect.width_mm * 0.5, dpi) as u32;
        let cy = mm_to_dots(rect.y_mm + rect.height_mm * 0.5, dpi) as u32;

        for (pan_x, expected) in [
            (-1.0, Rgb16::new(65535, 0, 0)),
            (1.0, Rgb16::new(0, 0, 65535)),
        ] {
            proj.spreads[0].image_slots[0].pan_x = pan_x;
            let buf = render_spread_16bit(&proj, 0, &images, None, dpi, false).expect("render");
            assert_eq!(buf.get_pixel(cx, cy), Some(expected), "pan_x = {pan_x}");
        }
    }

    #[test]
    fn renders_imposed_sheet_with_image_and_marks_at_exact_dimensions() {
        let mut proj = ZineProject::new("Render Test", ZineGeometry::default(), 8).expect("valid");
        apply_page_template(
            &mut proj,
            0,
            PageSide::Right,
            BuiltinTemplate::CoverClassicTitle,
        )
        .expect("cover");

        let asset_id = proj.photo_pool.add_asset(
            std::path::PathBuf::from("red.png"),
            64,
            64,
            WorkingColorSpace::Srgb,
            String::from("sRGB"),
        );
        proj.spreads[0].image_slots[0].asset_id = Some(asset_id);

        let mut images = LoadedImageMap::new();
        let red_buf =
            ImageBuffer16::new_solid(64, 64, Rgb16::new(50000, 10000, 10000)).expect("solid red");
        images.insert(asset_id, (red_buf, WorkingColorSpace::Srgb));

        let sheets = impose_saddle_stitch(8).expect("impose");
        let solved = solve_sheet_side(&proj, sheets[0].front).expect("solve");

        let dpi = 100;
        let buf = render_sheet_side_16bit(&proj, &solved, &images, None, dpi, false)
            .expect("render sheet");

        assert_eq!(buf.width, mm_to_dots(297.0, dpi) as u32);
        assert_eq!(buf.height, mm_to_dots(210.0, dpi) as u32);

        // Verify red photo landed on the right half (Page 1 = Front Cover)
        let sample_x = mm_to_dots(210.0, dpi) as u32;
        let sample_y = mm_to_dots(80.0, dpi) as u32;
        let px = buf.get_pixel(sample_x, sample_y).expect("pixel");
        assert!(
            px.r > 45000 && px.g < 15000,
            "expected red cover pixel, got {px:?}"
        );

        // Verify fold mark was drawn at exact center spine x = 148.5 mm above trim
        let spine_x = mm_to_dots(148.5, dpi) as u32;
        let mark_y = mm_to_dots(30.0, dpi) as u32; // between y=28 and y=33 mm
        let mark_px = buf.get_pixel(spine_x, mark_y).expect("mark pixel");
        assert!(
            mark_px.r < 20000,
            "expected dark fold mark pixel, got {mark_px:?}"
        );
    }

    fn calibration_side(is_back: bool, placement: ((f64, f64), bool), dpi: u32) -> ImageBuffer16 {
        let text = CalibrationText {
            heading: String::from("Duplex calibration"),
            lines: vec![String::from("Hold against the light.")],
        };
        render_duplex_calibration_sheet_16bit(
            CalibrationSide {
                sheet_size_mm: SizeMm {
                    width_mm: 297.0,
                    height_mm: 210.0,
                },
                is_back,
                back_placement: placement,
                text: &text,
            },
            dpi,
        )
        .expect("calibration side")
    }

    fn is_inked(buf: &ImageBuffer16, x_mm: f64, y_mm: f64, dpi: u32) -> bool {
        let px = buf
            .get_pixel(mm_to_dots(x_mm, dpi) as u32, mm_to_dots(y_mm, dpi) as u32)
            .expect("pixel");
        px.r < 60000 || px.g < 60000
    }

    #[test]
    fn renders_duplex_calibration_sheet_with_offset() {
        let dpi = 72;
        let front = calibration_side(false, ((0.0, 0.0), false), dpi);
        let back = calibration_side(true, ((2.0, -1.0), false), dpi);
        assert_eq!((front.width, front.height), (back.width, back.height));
        assert_ne!(front.data, back.data);
        // The centre cross's horizontal arm: on the front at 105 mm, on the back 1 mm higher.
        assert!(is_inked(&front, 148.5 + 6.0, 105.0, dpi));
        assert!(is_inked(&back, 150.5 + 6.0, 104.0, dpi));
        assert!(!is_inked(&back, 150.5 + 6.0, 107.0, dpi));
    }

    #[test]
    fn the_side_number_is_an_outline_and_the_arrow_points_to_the_top() {
        let dpi = 150;
        let front = calibration_side(false, ((0.0, 0.0), false), dpi);
        let inked_in = |x0: f64, x1: f64, y0: f64, y1: f64| {
            let mut n = 0;
            let mut total = 0;
            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    total += 1;
                    n += usize::from(is_inked(&front, x, y, dpi));
                    x += 0.5;
                }
                y += 0.5;
            }
            (n, total)
        };
        // The number box (left of the centre) has ink, but only a small part is inked.
        let (n, total) = inked_in(30.0, 132.0, 28.0, 182.0);
        assert!(n > 100, "no outline drawn ({n} of {total})");
        assert!(n * 8 < total, "the number looks filled ({n} of {total})");
        // The arrow tip sits near the top edge on the centre line, nothing near the bottom edge.
        assert!(
            (100..=140).any(|t| is_inked(&front, 148.5, f64::from(t) / 10.0, dpi)),
            "no arrow tip at the top"
        );
        assert!(!(1900..=2000).any(|t| is_inked(&front, 148.5, f64::from(t) / 10.0, dpi)));
    }

    #[test]
    fn turning_clockwise_puts_the_left_edge_on_top() {
        let mut buf = ImageBuffer16::new_solid(3, 2, Rgb16::WHITE).expect("buf");
        let red = Rgb8::new(200, 0, 0).to_rgb16();
        buf.set_pixel(0, 1, red); // bottom left
        let turned = rotate_buffer_90_cw(&buf).expect("turned");
        assert_eq!((turned.width, turned.height), (2, 3));
        // Bottom left goes to top left.
        assert_eq!(turned.get_pixel(0, 0), Some(red));
        assert_eq!(turned.get_pixel(1, 0), Some(Rgb16::WHITE));
    }

    #[test]
    fn on_a_portrait_page_number_and_text_stand_upright() {
        let text = CalibrationText {
            heading: String::from("Duplex calibration"),
            lines: vec![String::from("Hold against the light.")],
        };
        let dpi = 100;
        let page = render_duplex_calibration_sheet_16bit(
            CalibrationSide {
                sheet_size_mm: SizeMm {
                    width_mm: 210.0,
                    height_mm: 297.0,
                },
                is_back: false,
                back_placement: ((0.0, 0.0), false),
                text: &text,
            },
            dpi,
        )
        .expect("page");
        assert_eq!(page.width, mm_to_dots(210.0, dpi) as u32);
        // The arrow tip near the top edge on the centre line.
        assert!((100..=140).any(|t| is_inked(&page, 105.0, f64::from(t) / 10.0, dpi)));
        // Instructions below the centre, the number above it.
        let inked_rows = |y0: f64, y1: f64| {
            let mut n = 0;
            let mut y = y0;
            while y < y1 {
                let mut x = 30.0;
                while x < 180.0 {
                    n += usize::from(is_inked(&page, x, y, dpi));
                    x += 0.5;
                }
                y += 0.5;
            }
            n
        };
        assert!(inked_rows(166.0, 180.0) > 20, "no text below the centre");
        assert!(inked_rows(30.0, 130.0) > 100, "no number above the centre");
    }

    #[test]
    fn a_long_edge_back_is_turned_like_the_zine_backs() {
        let dpi = 72;
        let back = calibration_side(true, ((0.0, 0.0), true), dpi);
        // Turned 180°: the arrow tip is now at the bottom edge.
        assert!((100..=140).any(|t| is_inked(&back, 148.5, 210.0 - f64::from(t) / 10.0, dpi)));
        assert!(!(100..=140).any(|t| is_inked(&back, 148.5, f64::from(t) / 10.0, dpi)));
    }
}
