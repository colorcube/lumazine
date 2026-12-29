//! Pixel buffers for a native shell: the colour-managed preview of the canvas (spread or print
//! sheet side, 16 bit RGBA in the display colour space), sRGB thumbnails for the docks, and
//! the text boxes as RGBA overlays (text is drawn over the preview so it stays sharp at every
//! zoom, as in the egui shell).

use crate::controller::{CanvasMode, Controller};
use lumaprint_cms::{IccProfile, WorkingColorSpace};
use lumaprint_color::{ImageBuffer16, Rgb16};
use lumaprint_geom::RectMm;
use lumazine_doc::{AssetId, TextSlot};
use lumazine_impose::{SheetSide, impose_saddle_stitch, solve_sheet_side};
use lumazine_render::render_sheet_side_16bit;

/// An image of `width × height` pixels with 4 interleaved channels (`RGBA`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba<T> {
    pub width: u32,
    pub height: u32,
    pub data: Vec<T>,
}

/// Preview resolutions: the smallest step that covers the screen resolution of the sheet.
pub const PREVIEW_DPI_STEPS: [u32; 4] = [150, 225, 300, 400];

/// Preview resolution for a canvas scale of `screen_px_per_mm` physical pixels per millimeter.
#[must_use]
pub fn preview_dpi_for(screen_px_per_mm: f64) -> u32 {
    let needed = screen_px_per_mm * 25.4;
    PREVIEW_DPI_STEPS
        .into_iter()
        .find(|dpi| f64::from(*dpi) >= needed * 0.9)
        .unwrap_or(PREVIEW_DPI_STEPS[PREVIEW_DPI_STEPS.len() - 1])
}

fn rgba16(buf: &ImageBuffer16) -> Rgba<u16> {
    let mut data = Vec::with_capacity(buf.data.len() / 3 * 4);
    for px in buf.data.as_chunks::<3>().0 {
        data.extend_from_slice(px);
        data.push(u16::MAX);
    }
    Rgba {
        width: buf.width,
        height: buf.height,
        data,
    }
}

/// Renders a side of print sheet `sheet` (16 bit RGB, display space when `for_screen`).
fn render_sheet(
    ctrl: &Controller,
    sheet: usize,
    side: SheetSide,
    dpi: u32,
    for_screen: bool,
) -> Option<ImageBuffer16> {
    let project = &ctrl.session.project;
    let sheets = impose_saddle_stitch(project.page_count).ok()?;
    let s = sheets.get(sheet)?;
    let pages = match side {
        SheetSide::Front => s.front,
        SheetSide::Back => s.back,
    };
    let solved = solve_sheet_side(project, pages).ok()?;
    let paper = project.print_setup.paper_for_sheet(s.is_cover_sheet);
    let icc = paper
        .icc_profile_path
        .as_ref()
        .and_then(|p| IccProfile::from_file(p).ok());
    render_sheet_side_16bit(
        project,
        &solved,
        &ctrl.session.loaded_images,
        icc.as_ref(),
        dpi,
        for_screen,
    )
    .ok()
}

/// Renders what the canvas shows at `dpi`: the active spread without its text (drawn as
/// overlays, see [`text_box`]), or the active print sheet side with everything.
#[must_use]
pub fn canvas_preview(ctrl: &Controller, dpi: u32) -> Option<Rgba<u16>> {
    let dpi = dpi.clamp(24, 600);
    let buf = match ctrl.mode {
        CanvasMode::Spread => ctrl
            .session
            .render_spread_with_options(ctrl.active_spread, dpi, true, false)
            .ok()?,
        CanvasMode::Sheets => render_sheet(ctrl, ctrl.active_sheet, ctrl.sheet_side, dpi, true)?,
    };
    Some(rgba16(&buf))
}

/// Size of the canvas content in mm: the spread, or the print sheet.
#[must_use]
pub fn canvas_size_mm(ctrl: &Controller) -> (f64, f64) {
    let g = &ctrl.session.project.geometry;
    let s = match ctrl.mode {
        CanvasMode::Spread => g.spread_size(),
        CanvasMode::Sheets => g.sheet_size,
    };
    (s.width_mm.max(1.0), s.height_mm.max(1.0))
}

/// Thumbnail of spread `index` for the sheet list (8 bit sRGB RGBA, about `long_px` wide).
#[must_use]
pub fn spread_thumbnail(ctrl: &Controller, index: usize, long_px: u32) -> Option<Rgba<u8>> {
    let s = ctrl.session.project.geometry.spread_size();
    let long_mm = s.width_mm.max(s.height_mm).max(10.0);
    let dpi = ((f64::from(long_px.clamp(16, 1024)) * 25.4 / long_mm).ceil() as u32).clamp(8, 150);
    let buf = ctrl.session.render_spread(index, dpi, true).ok()?;
    let space = ctrl.session.project.print_setup.display_space;
    Some(scaled_rgba8(
        &buf,
        space,
        WorkingColorSpace::Srgb,
        long_px,
        long_px,
    ))
}

/// Thumbnail of pool photo `id` that fits `max_w × max_h` (8 bit sRGB RGBA).
#[must_use]
pub fn pool_thumbnail(ctrl: &Controller, id: AssetId, max_w: u32, max_h: u32) -> Option<Rgba<u8>> {
    let (buf, space) = ctrl.session.loaded_images.get(&id)?;
    Some(scaled_rgba8(
        buf,
        *space,
        WorkingColorSpace::Srgb,
        max_w.max(1),
        max_h.max(1),
    ))
}

/// Cache key of a text box raster: changes with text, format and frame size.
#[must_use]
pub fn text_box_key(slot: &TextSlot, rect_mm: RectMm) -> String {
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
    (rect_mm.width_mm.to_bits(), rect_mm.height_mm.to_bits()).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Text frame `slot` of the active spread rasterized at `px_per_mm` (RGBA 8 bit, text colour
/// with coverage as alpha, not premultiplied), as it prints.
#[must_use]
pub fn text_box(ctrl: &Controller, slot: lumazine_doc::SlotId, px_per_mm: f32) -> Option<Rgba<u8>> {
    const MAX_PX: f32 = 4096.0;
    let s = ctrl.text_slot(slot)?;
    let rect = ctrl.text_rect_mm(slot)?;
    let px_per_mm = px_per_mm.clamp(0.5, 64.0);
    let w = (rect.width_mm as f32 * px_per_mm).ceil().clamp(1.0, MAX_PX) as usize;
    let h = (rect.height_mm as f32 * px_per_mm)
        .ceil()
        .clamp(1.0, MAX_PX) as usize;
    let size_mm = (rect.width_mm as f32, rect.height_mm as f32);
    let style = lumazine_render::text_style(s, size_mm);
    let mut alpha = vec![0.0_f32; w * h];
    lumaprint_text::rasterize(&s.text, &style, size_mm, px_per_mm, |x, y, a| {
        if x >= 0
            && y >= 0
            && (x as usize) < w
            && let Some(v) = alpha.get_mut(y as usize * w + x as usize)
        {
            *v = v.max(a);
        }
    });
    let (r, g, b) = (s.color.r, s.color.g, s.color.b);
    let mut data = Vec::with_capacity(w * h * 4);
    for a in alpha {
        data.extend_from_slice(&[r, g, b, (a.clamp(0.0, 1.0) * 255.0).round() as u8]);
    }
    Some(Rgba {
        width: w as u32,
        height: h as u32,
        data,
    })
}

/// Box-filtered downscale of `buf` into `max_w × max_h` (aspect kept, never enlarged),
/// converted from `src` to `dst`.
#[must_use]
pub fn scaled_rgba8(
    buf: &ImageBuffer16,
    src: WorkingColorSpace,
    dst: WorkingColorSpace,
    max_w: u32,
    max_h: u32,
) -> Rgba<u8> {
    let src_w = buf.width.max(1);
    let src_h = buf.height.max(1);
    let scale = (f64::from(max_w) / f64::from(src_w))
        .min(f64::from(max_h) / f64::from(src_h))
        .min(1.0);
    let dst_w = ((f64::from(src_w) * scale).round() as u32).max(1);
    let dst_h = ((f64::from(src_h) * scale).round() as u32).max(1);
    let mut data = Vec::with_capacity(dst_w as usize * dst_h as usize * 4);
    for dy in 0..dst_h {
        let sy0 = ((u64::from(dy) * u64::from(src_h)) / u64::from(dst_h)) as u32;
        let sy1 = (((u64::from(dy + 1) * u64::from(src_h)) / u64::from(dst_h)) as u32)
            .max(sy0 + 1)
            .min(src_h);
        let step_y = ((sy1 - sy0) / 3).max(1);
        for dx in 0..dst_w {
            let sx0 = ((u64::from(dx) * u64::from(src_w)) / u64::from(dst_w)) as u32;
            let sx1 = (((u64::from(dx + 1) * u64::from(src_w)) / u64::from(dst_w)) as u32)
                .max(sx0 + 1)
                .min(src_w);
            let step_x = ((sx1 - sx0) / 3).max(1);
            let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
            let mut sy = sy0;
            while sy < sy1 {
                let mut sx = sx0;
                while sx < sx1 {
                    if let Some(p) = buf.get_pixel(sx, sy) {
                        r += u64::from(p.r);
                        g += u64::from(p.g);
                        b += u64::from(p.b);
                        n += 1;
                    }
                    sx += step_x;
                }
                sy += step_y;
            }
            let n = n.max(1);
            let avg = Rgb16 {
                r: (r / n) as u16,
                g: (g / n) as u16,
                b: (b / n) as u16,
            };
            let px = if src == dst {
                avg
            } else {
                src.convert_pixel_to(avg, dst)
            };
            data.push(((u32::from(px.r) + 128) / 257) as u8);
            data.push(((u32::from(px.g) + 128) / 257) as u8);
            data.push(((u32::from(px.b) + 128) / 257) as u8);
            data.push(255);
        }
    }
    Rgba {
        width: dst_w,
        height: dst_h,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::CanvasMode;
    use crate::settings::SharedSettings;

    #[test]
    fn preview_dpi_follows_the_zoom() {
        assert_eq!(preview_dpi_for(2.0), 150);
        assert_eq!(preview_dpi_for(10.0), 300);
        assert_eq!(preview_dpi_for(100.0), 400);
    }

    #[test]
    fn previews_and_thumbnails_have_matching_sizes() {
        let mut c = Controller::with_settings(SharedSettings::default());
        let img = canvas_preview(&c, 30).expect("spread preview");
        assert_eq!(img.data.len(), img.width as usize * img.height as usize * 4);
        let (w, h) = canvas_size_mm(&c);
        assert!((f64::from(img.width) / f64::from(img.height) - w / h).abs() < 0.05);
        c.mode = CanvasMode::Sheets;
        assert!(canvas_preview(&c, 30).is_some());
        let t = spread_thumbnail(&c, 1, 120).expect("thumbnail");
        assert!(t.width <= 120 && t.height <= 120);
    }

    #[test]
    fn text_boxes_are_rasterized_in_their_colour() {
        let mut c = Controller::with_settings(SharedSettings::default());
        c.select_spread(1);
        let slot = c.session.project.spreads[1].image_slots[0].id;
        c.turn_into_text_frame(slot, "Hello".into());
        let img = text_box(&c, slot, 4.0).expect("text box");
        assert_eq!(img.data.len(), img.width as usize * img.height as usize * 4);
        assert!(img.data.as_chunks::<4>().0.iter().any(|p| p[3] > 128));
    }
}
