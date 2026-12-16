//! L3 Multithreaded 16-Bit Spread & Imposed Sheet Renderer (`lumazine-render`).
//!
//! Renders both logical editor spreads (`render_spread_16bit`) and physically imposed
//! print sheets (`render_sheet_side_16bit`) in full 16-bit RGB (`ImageBuffer16`), with:
//! - Parallel Lanczos3 image resampling (`rayon`) honoring `ImageFit`, `pan`, `zoom`, and 90° rotation
//! - Spine-safe bleed clipping on imposed sheets
//! - Minimalist text slot rasterization (`ab_glyph` + `fontdb`) directly in 16-bit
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

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use lumaprint_cms::{IccProfile, WorkingColorSpace};
use lumaprint_color::{ColorError, ImageBuffer16, Rgb8, Rgb16};
use lumaprint_geom::{MM_PER_INCH, PT_PER_INCH, RectMm, SizeMm, mm_to_dots, place_image_in_frame};
use lumazine_doc::{AssetId, ImageFit, ImageSlot, PaperProfile, TextAlign, TextSlot, ZineProject};
use lumazine_grid::solve_spread_layout;
use lumazine_impose::{MarkLineMm, SolvedSheetSide};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::OnceLock;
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
        if let Some(slot) = spread.find_image_slot(solved_slot.slot_id) {
            if let Some(asset_id) = slot.asset_id {
                if let Some((src_buf, src_space)) = images.get(&asset_id) {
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
        }
    }

    if include_text {
        for solved_text in &solved.text_rects {
            if let Some(tslot) = spread.find_text_slot(solved_text.slot_id) {
                if tslot.visible && !tslot.text.is_empty() {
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

/// Renders a manual duplex alignment calibration sheet (`is_back = false` for Pass 1, `true` for Pass 2).
/// Printing front & back and holding the sheet to light reveals exact X/Y feed drift in millimeters.
pub fn render_duplex_calibration_sheet_16bit(
    sheet_size_mm: SizeMm,
    is_back: bool,
    duplex_offset_mm: (f64, f64),
    target_dpi: u32,
) -> Result<ImageBuffer16, RenderError> {
    let w_px = mm_to_dots(sheet_size_mm.width_mm, target_dpi).max(1) as u32;
    let h_px = mm_to_dots(sheet_size_mm.height_mm, target_dpi).max(1) as u32;
    let mut canvas = ImageBuffer16::new_solid(w_px, h_px, Rgb16::WHITE)?;

    let (dx, dy) = if is_back {
        duplex_offset_mm
    } else {
        (0.0, 0.0)
    };
    let color = if is_back {
        Rgb8::new(180, 30, 30).to_rgb16() // dark red on back side for instant visual contrast
    } else {
        Rgb8::new(20, 20, 20).to_rgb16() // crisp black on front side
    };

    let inset = 20.0;
    let cx = sheet_size_mm.width_mm * 0.5 + dx;
    let cy = sheet_size_mm.height_mm * 0.5 + dy;
    let targets = [
        (inset + dx, inset + dy),
        (sheet_size_mm.width_mm - inset + dx, inset + dy),
        (inset + dx, sheet_size_mm.height_mm - inset + dy),
        (
            sheet_size_mm.width_mm - inset + dx,
            sheet_size_mm.height_mm - inset + dy,
        ),
        (cx, cy),
    ];

    for (tx, ty) in targets {
        // Crosshair ±8 mm
        draw_mark_line_mm(
            &mut canvas,
            MarkLineMm {
                x0_mm: tx - 8.0,
                y0_mm: ty,
                x1_mm: tx + 8.0,
                y1_mm: ty,
                is_fold_mark: false,
            },
            color,
            target_dpi,
        );
        draw_mark_line_mm(
            &mut canvas,
            MarkLineMm {
                x0_mm: tx,
                y0_mm: ty - 8.0,
                x1_mm: tx,
                y1_mm: ty + 8.0,
                is_fold_mark: false,
            },
            color,
            target_dpi,
        );
        // 1 mm ruler ticks along +X and +Y for direct measurement
        for step in -5i32..=5 {
            if step == 0 {
                continue;
            }
            let tick = if step % 5 == 0 { 2.5 } else { 1.2 };
            let fstep = f64::from(step);
            draw_mark_line_mm(
                &mut canvas,
                MarkLineMm {
                    x0_mm: tx + fstep,
                    y0_mm: ty - tick,
                    x1_mm: tx + fstep,
                    y1_mm: ty + tick,
                    is_fold_mark: false,
                },
                color,
                target_dpi,
            );
            draw_mark_line_mm(
                &mut canvas,
                MarkLineMm {
                    x0_mm: tx - tick,
                    y0_mm: ty + fstep,
                    x1_mm: tx + tick,
                    y1_mm: ty + fstep,
                    is_fold_mark: false,
                },
                color,
                target_dpi,
            );
        }
    }

    Ok(canvas)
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
        if let Some(slot) = spread.find_image_slot(solved_slot.slot_id) {
            if let Some(asset_id) = slot.asset_id {
                if let Some((src_buf, src_space)) = images.get(&asset_id) {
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
        if let Some(tslot) = spread.find_text_slot(solved_text.slot_id) {
            if tslot.visible && !tslot.text.is_empty() {
                draw_text_slot(canvas, canvas_space, tslot, sheet_rect, clip_mm, target_dpi);
            }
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

/// Global system font database loaded lazily once.
fn system_font_db() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// Resolves font bytes from `fontdb` for `family_name` (falling back to Sans-Serif / any loaded font).
fn load_font_bytes(family_name: &str) -> Option<Vec<u8>> {
    let db = system_font_db();
    let trimmed = family_name.trim();
    let query_families = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("sans") {
        vec![fontdb::Family::SansSerif]
    } else if trimmed.eq_ignore_ascii_case("serif") {
        vec![fontdb::Family::Serif]
    } else if trimmed.eq_ignore_ascii_case("mono") || trimmed.eq_ignore_ascii_case("monospace") {
        vec![fontdb::Family::Monospace]
    } else {
        vec![fontdb::Family::Name(trimmed), fontdb::Family::SansSerif]
    };

    let query = fontdb::Query {
        families: &query_families,
        ..fontdb::Query::default()
    };
    let face_id = db
        .query(&query)
        .or_else(|| db.faces().next().map(|f| f.id))?;
    db.with_face_data(face_id, |data, _| data.to_vec())
}

/// Rasterizes a minimalist `TextSlot` onto the 16-bit canvas using `ab_glyph` with anti-aliased 16-bit alpha blending.
fn draw_text_slot(
    canvas: &mut ImageBuffer16,
    canvas_space: WorkingColorSpace,
    slot: &TextSlot,
    rect_mm: RectMm,
    clip_mm: RectMm,
    dpi: u32,
) {
    let Some(font_bytes) = load_font_bytes(&slot.font_family) else {
        return;
    };
    let Ok(font) = FontRef::try_from_slice(&font_bytes) else {
        return;
    };

    let scale_px = ((f64::from(slot.font_size_pt.max(4.0)) / PT_PER_INCH) * f64::from(dpi)) as f32;
    let scale = PxScale::from(scale_px);
    let scaled_font = font.as_scaled(scale);

    let x0 = mm_to_dots(rect_mm.x_mm, dpi);
    let y0 = mm_to_dots(rect_mm.y_mm, dpi);
    let box_w = mm_to_dots(rect_mm.width_mm, dpi).max(1) as f32;

    let clip_x0 = mm_to_dots(clip_mm.x_mm, dpi).clamp(0, canvas.width as i32);
    let clip_y0 = mm_to_dots(clip_mm.y_mm, dpi).clamp(0, canvas.height as i32);
    let clip_x1 = mm_to_dots(clip_mm.x_mm + clip_mm.width_mm, dpi).clamp(0, canvas.width as i32);
    let clip_y1 = mm_to_dots(clip_mm.y_mm + clip_mm.height_mm, dpi).clamp(0, canvas.height as i32);

    let ink = srgb_to_canvas(slot.color, canvas_space);
    let line_height =
        (scaled_font.ascent() - scaled_font.descent() + scaled_font.line_gap()).max(scale_px);
    let mut baseline_y = (y0 as f32) + scaled_font.ascent();

    for line in slot.text.lines() {
        // Measure line width for alignment
        let mut line_w = 0.0f32;
        let mut prev_id = None;
        for ch in line.chars() {
            let gid = scaled_font.glyph_id(ch);
            if let Some(prev) = prev_id {
                line_w += scaled_font.kern(prev, gid);
            }
            line_w += scaled_font.h_advance(gid);
            prev_id = Some(gid);
        }

        let start_x = match slot.align {
            TextAlign::Left => x0 as f32,
            TextAlign::Center => (x0 as f32) + ((box_w - line_w) * 0.5).max(0.0),
            TextAlign::Right => (x0 as f32) + (box_w - line_w).max(0.0),
        };

        let mut pen_x = start_x;
        let mut prev_gid = None;
        for ch in line.chars() {
            let gid = scaled_font.glyph_id(ch);
            if let Some(prev) = prev_gid {
                pen_x += scaled_font.kern(prev, gid);
            }
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(pen_x, baseline_y));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let alpha = cov.clamp(0.0, 1.0);
                    if alpha <= 1e-4 {
                        return;
                    }
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if px >= clip_x0 && px < clip_x1 && py >= clip_y0 && py < clip_y1 {
                        if let Some(bg) = canvas.get_pixel(px as u32, py as u32) {
                            let inv = 1.0 - alpha;
                            let blended = Rgb16::new(
                                (f32::from(ink.r) * alpha + f32::from(bg.r) * inv).round() as u16,
                                (f32::from(ink.g) * alpha + f32::from(bg.g) * inv).round() as u16,
                                (f32::from(ink.b) * alpha + f32::from(bg.b) * inv).round() as u16,
                            );
                            canvas.set_pixel(px as u32, py as u32, blended);
                        }
                    }
                });
            }
            pen_x += scaled_font.h_advance(gid);
            prev_gid = Some(gid);
        }

        baseline_y += line_height;
    }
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

    #[test]
    fn renders_duplex_calibration_sheet_with_offset() {
        let sz = SizeMm {
            width_mm: 297.0,
            height_mm: 210.0,
        };
        let front =
            render_duplex_calibration_sheet_16bit(sz, false, (0.0, 0.0), 72).expect("front");
        let back = render_duplex_calibration_sheet_16bit(sz, true, (2.0, -1.0), 72).expect("back");
        assert_eq!(front.width, back.width);
        assert_eq!(front.height, back.height);
        assert_ne!(front.data, back.data);
    }
}
