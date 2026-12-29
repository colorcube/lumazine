//! JSON view models for a native shell: everything a dock, menu or dialog shows, with the
//! texts already translated. Each `fn` builds one query answer; [`query`] dispatches by name.

use crate::controller::{CanvasMode, Controller};
use crate::settings::GridViewStyle;
use lumaprint_cms::{RenderingIntent, ViewingLight, WorkingColorSpace};
use lumaprint_geom::RectMm;
use lumaprint_i18n::{localize_decimal, tr};
use lumaprint_text::FontFace;
use lumazine_doc::{
    BleedEdges, GutterRule, MarkMode, PaperProfile, TextFormatStyle, TextSlotFormat, TextStyleId,
};
use lumazine_grid::{
    BuiltinTemplate, PageSide, is_gutter_crossing_allowed, layout_frames, project_grid_rect_mm,
    solve_spread_layout,
};
use lumazine_impose::{PrintPassKind, build_print_passes, impose_saddle_stitch};
use serde_json::{Value, json};
use std::sync::OnceLock;

/// The overlap of two rectangles (`None` if they do not overlap).
fn intersect_mm(a: RectMm, b: RectMm) -> Option<RectMm> {
    let x0 = a.x_mm.max(b.x_mm);
    let y0 = a.y_mm.max(b.y_mm);
    let x1 = (a.x_mm + a.width_mm).min(b.x_mm + b.width_mm);
    let y1 = (a.y_mm + a.height_mm).min(b.y_mm + b.height_mm);
    (x1 > x0 && y1 > y0).then_some(RectMm {
        x_mm: x0,
        y_mm: y0,
        width_mm: x1 - x0,
        height_mm: y1 - y0,
    })
}

/// Millimetres with one decimal and the locale's decimal separator.
#[must_use]
pub fn fmt_mm(mm: f64) -> String {
    localize_decimal(format!("{mm:.1}"))
}

/// Answers query `name` (`args` as the query needs them).
#[must_use]
pub fn query(ctrl: &Controller, name: &str, args: &Value) -> Value {
    let f = |key: &str, default: f64| args.get(key).and_then(Value::as_f64).unwrap_or(default);
    match name {
        "state" => state(ctrl),
        "pool" => pool(ctrl),
        "spreads" => spreads(ctrl),
        "sheets" => sheets(ctrl),
        "overlay" => ctrl.overlay(f("mm_per_px", 0.25)),
        "format" => format_tab(ctrl),
        "layout" => layout_tab(ctrl),
        "styles" => styles(ctrl),
        "text_bar" => text_bar(ctrl),
        "output" => output(ctrl),
        "printer.inner" => printer(ctrl, false),
        "printer.cover" => printer(ctrl, true),
        "calibration" => calibration(ctrl),
        "fonts" => fonts(ctrl),
        _ => Value::Null,
    }
}

// ---------------------------------------------------------------------- state

/// Window state: title, view, selection, undo, toggles, soft proof, recent projects.
#[must_use]
pub fn state(ctrl: &Controller) -> Value {
    let p = &ctrl.session.project;
    let sp = p.print_setup.softproof;
    let photo = ctrl.selected_photo_slot();
    let any_placed = p
        .spreads
        .iter()
        .flat_map(|s| &s.image_slots)
        .any(|s| s.asset_id.is_some());
    json!({
        "generation": ctrl.generation(),
        "title": ctrl.title(),
        "project_name": ctrl.project_name(),
        "project_path": ctrl.project_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
        "modified": ctrl.is_modified(),
        "mode": ctrl.mode,
        "active_spread": ctrl.active_spread,
        "active_side": ctrl.active_side,
        "spread_count": p.spreads.len(),
        "page_count": p.page_count,
        "sheet_count": p.page_count / 4,
        "can_remove_pages": p.page_count >= 8,
        "active_sheet": ctrl.active_sheet,
        "sheet_side": ctrl.sheet_side,
        "can_undo": ctrl.session.can_undo(),
        "can_redo": ctrl.session.can_redo(),
        "show_guides": ctrl.show_guides,
        "show_grid": ctrl.show_grid,
        "show_rulers": ctrl.show_rulers,
        "canvas_backdrop": ctrl.settings.canvas_backdrop,
        "grid_style": ctrl.settings.grid_view_style,
        "default_fit": ctrl.settings.default_image_fit,
        "screen_px_per_mm": ctrl.settings.screen_pixels_per_mm,
        "selected_slot": ctrl.selected_slot.map(|s| s.0),
        "editing_text": ctrl.editing_text.map(|s| s.0),
        "has_selection": ctrl.selected_slot.is_some(),
        "photo": photo.map(|s| json!({
            "slot": s.id.0,
            "fit": s.fit,
            "align": s.align,
            "zoom": s.zoom,
            "pan_x": s.pan_x,
            "pan_y": s.pan_y,
        })),
        "any_placed": any_placed,
        "pool_count": p.photo_pool.assets.len(),
        "softproof": {
            "enabled": sp.enabled,
            "paper_white": sp.simulate_paper_white,
            "gamut_warning": sp.gamut_warning,
            "light": sp.viewing_light,
            "lights": ViewingLight::ALL.iter().map(|l| json!({ "key": l, "label": l.label() })).collect::<Vec<_>>(),
        },
        "display_space": p.print_setup.display_space,
        "display_space_name": p.print_setup.display_space.name(),
        "recent_projects": ctrl.settings.recent_projects.iter().map(|p| json!({
            "path": p.to_string_lossy(),
            "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        })).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------- pool, sheet list

/// Pages that show photo `id`: *Cover*, *S.2/3* …
fn asset_pages(ctrl: &Controller, id: lumazine_doc::AssetId) -> String {
    let mut labels = Vec::new();
    for (idx, spread) in ctrl.session.project.spreads.iter().enumerate() {
        if spread.image_slots.iter().any(|s| s.asset_id == Some(id)) {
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

/// The image pool: `{unused_only, items: [{id, name, detail, uses, pages, selected}]}`.
#[must_use]
pub fn pool(ctrl: &Controller) -> Value {
    let usage = ctrl.session.project.photo_usage_counts();
    let items: Vec<Value> = ctrl
        .session
        .project
        .photo_pool
        .assets
        .values()
        .map(|a| {
            let uses = usage.get(&a.id).copied().unwrap_or(0);
            json!({
                "id": a.id.0,
                "name": a.display_name,
                "detail": format!("{}×{}", a.width_px, a.height_px),
                "width": a.width_px,
                "height": a.height_px,
                "uses": uses,
                "pages": asset_pages(ctrl, a.id),
                "selected": ctrl.selected_pool_asset == Some(a.id),
            })
        })
        .collect();
    json!({ "unused_only": ctrl.pool_unused_only, "items": items })
}

/// The sheet list: label, and per spread a card with caption and its image frames (fractions
/// of the spread, for dropping photos on a frame of the thumbnail).
#[must_use]
pub fn spreads(ctrl: &Controller) -> Value {
    let p = &ctrl.session.project;
    let center = p.center_spread_index();
    let cards: Vec<Value> = p
        .spreads
        .iter()
        .enumerate()
        .map(|(idx, spread)| {
            let filled = spread
                .image_slots
                .iter()
                .filter(|s| s.asset_id.is_some())
                .count();
            let total = spread.image_slots.len();
            let (l, r) = (spread.left_page_number, spread.right_page_number);
            let caption = if idx == 0 {
                format!("{} [{l}/{r}] ({filled}/{total})", tr!("Cover"))
            } else if idx == center {
                format!("★ {l}-{r} ({filled}/{total})")
            } else {
                tr!(
                    "p. {left}-{right} ({filled}/{total})",
                    left = l,
                    right = r,
                    filled = filled,
                    total = total
                )
            };
            let slots: Vec<Value> = solve_spread_layout(p, idx)
                .map(|solved| {
                    let (w, h) = (
                        solved.spread_width_mm.max(1.0),
                        solved.spread_height_mm.max(1.0),
                    );
                    solved
                        .image_rects
                        .iter()
                        .map(|sr| {
                            let slot = spread.find_image_slot(sr.slot_id);
                            let asset = slot.and_then(|s| s.asset_id);
                            let norm = |r: RectMm| {
                                [r.x_mm / w, r.y_mm / h, r.width_mm / w, r.height_mm / h]
                            };
                            // The visible part of the photo (a fitted photo leaves the rest of the
                            // frame empty): what can be grabbed on the card.
                            let photo = slot
                                .and_then(|s| crate::canvas::photo_placement(ctrl, s, sr.rect_mm))
                                .and_then(|(draw, _)| intersect_mm(draw, sr.rect_mm))
                                .map(norm);
                            json!({
                                "slot": sr.slot_id.0,
                                "rect": norm(sr.rect_mm),
                                "filled": asset.is_some(),
                                "asset": asset.map(|a| a.0),
                                "photo": photo,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({
                "index": idx,
                "caption": caption,
                "active": ctrl.active_spread == idx && ctrl.mode == CanvasMode::Spread,
                "slots": slots,
            })
        })
        .collect();
    let s = p.geometry.spread_size();
    json!({
        "label": format!("{} {} ({} {})", p.page_count, tr!("pages"), p.page_count / 4, tr!("sheets")),
        "can_remove": p.page_count >= 8,
        "aspect": s.width_mm / s.height_mm.max(1.0),
        "cards": cards,
    })
}

/// Buttons of the print sheets view: `[{sheet, side, label, tooltip, active}]`.
#[must_use]
pub fn sheets(ctrl: &Controller) -> Value {
    let Ok(sheets) = impose_saddle_stitch(ctrl.session.project.page_count) else {
        return json!([]);
    };
    let mut out = Vec::new();
    for sheet in &sheets {
        for (side, sp) in [
            (lumazine_impose::SheetSide::Front, sheet.front),
            (lumazine_impose::SheetSide::Back, sheet.back),
        ] {
            let (short, name) = match side {
                lumazine_impose::SheetSide::Front => (tr!("F"), tr!("Front")),
                lumazine_impose::SheetSide::Back => (tr!("B"), tr!("Back")),
            };
            out.push(json!({
                "sheet": sheet.sheet_index,
                "side": side,
                "label": tr!(
                    "Sheet {sheet}{side} ({left}|{right})",
                    sheet = sheet.sheet_index + 1,
                    side = short,
                    left = sp.left_page,
                    right = sp.right_page
                ),
                "tooltip": tr!(
                    "Sheet {sheet}{cover} · {side}: p. {left} | p. {right}",
                    sheet = sheet.sheet_index + 1,
                    cover = if sheet.is_cover_sheet { tr!(" (Cover)") } else { "" },
                    side = name,
                    left = sp.left_page,
                    right = sp.right_page,
                ),
                "active": ctrl.active_sheet == sheet.sheet_index && ctrl.sheet_side == side,
            }));
        }
    }
    Value::Array(out)
}

// ---------------------------------------------------------------------- settings: Format

/// A format preset: label, sheet, trim (mm), bleed (mm).
pub type FormatPreset = (&'static str, (f64, f64), (f64, f64), f64);

/// The format presets of the *Format* tab.
pub const FORMAT_PRESETS: [FormatPreset; 4] = [
    ("140×140 / A4", (297.0, 210.0), (140.0, 140.0), 2.0),
    ("A5 / A4", (297.0, 210.0), (148.0, 210.0), 0.0),
    ("A4 / A3", (420.0, 297.0), (210.0, 297.0), 0.0),
    ("200×200 / A3+", (483.0, 329.0), (200.0, 200.0), 3.0),
];

/// Settings tab *Format*.
#[must_use]
pub fn format_tab(ctrl: &Controller) -> Value {
    let p = &ctrl.session.project;
    let g = &p.geometry;
    let presets: Vec<Value> = FORMAT_PRESETS
        .iter()
        .map(|(label, sheet, trim, bleed)| {
            let active = (g.sheet_size.width_mm - sheet.0).abs() < 0.5
                && (g.sheet_size.height_mm - sheet.1).abs() < 0.5
                && (g.trim_size.width_mm - trim.0).abs() < 0.5
                && (g.trim_size.height_mm - trim.1).abs() < 0.5
                && (g.bleed_mm - bleed).abs() < 0.1;
            json!({ "label": label, "active": active })
        })
        .collect();
    let fit = p.sheet_fit_report();
    let (fit_text, fit_detail) = if fit.fits_on_sheet {
        (
            tr!("✓ Fits on physical sheet").to_string(),
            format!(
                "{}: X = {} mm | Y = {} mm",
                tr!("Free margin"),
                fmt_mm(fit.free_margin_x_mm),
                fmt_mm(fit.free_margin_y_mm)
            ),
        )
    } else {
        (
            format!(
                "⚠ {}: B +{} mm, H +{} mm",
                tr!("Exceeds sheet"),
                fmt_mm(fit.missing_width_mm),
                fmt_mm(fit.missing_height_mm)
            ),
            String::new(),
        )
    };
    json!({
        "title": p.title,
        "presets": presets,
        "custom": !presets.iter().any(|p| p["active"] == true),
        "geometry": g,
        "fits": fit.fits_on_sheet,
        "fit_text": fit_text,
        "fit_detail": fit_detail,
        "mark_mode": p.print_setup.mark_mode,
        "mark_modes": [
            { "key": MarkMode::CropAndFoldMarks, "label": tr!("Crop & Fold") },
            { "key": MarkMode::FoldMarksOnly, "label": tr!("Fold Only") },
            { "key": MarkMode::Off, "label": tr!("Off") },
        ],
        "gutter_rule": p.gutter_rule,
        "gutter_rules": [
            { "key": GutterRule::OnlyCenterSpread, "label": tr!("Only Center") },
            { "key": GutterRule::AllSpreads, "label": tr!("All Spreads") },
            { "key": GutterRule::Never, "label": tr!("Never") },
        ],
    })
}

// ---------------------------------------------------------------------- settings: Layout

/// Name of a built-in layout.
#[must_use]
pub fn layout_name(template: BuiltinTemplate) -> &'static str {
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

/// Settings tab *Layout*: page layouts for the active page (with their frames as fractions of
/// the page or spread for the previews) and the margins.
#[must_use]
pub fn layout_tab(ctrl: &Controller) -> Value {
    let p = &ctrl.session.project;
    let Some(spread) = p.spreads.get(ctrl.active_spread) else {
        return Value::Null;
    };
    let side = ctrl.active_side;
    let (page_no, side_label, current) = match side {
        PageSide::Left => (spread.left_page_number, tr!("left"), &spread.left_layout),
        PageSide::Right => (spread.right_page_number, tr!("right"), &spread.right_layout),
    };
    let both = spread.left_layout.is_some() && spread.left_layout == spread.right_layout;
    let spread_allowed = is_gutter_crossing_allowed(p, ctrl.active_spread);
    let g = &p.geometry;
    let (trim_w, trim_h) = (
        g.trim_size.width_mm.max(1.0),
        g.trim_size.height_mm.max(1.0),
    );
    let margins = p.effective_margins(ctrl.active_spread);
    let (cols, rows) = (p.page_grid_cols, p.page_grid_rows);
    let templates: Vec<Value> = BuiltinTemplate::ALL
        .into_iter()
        .filter(|t| spread_allowed || !t.is_full_spread())
        .map(|t| {
            let full = t.is_full_spread();
            let width = if full { trim_w * 2.0 } else { trim_w };
            let x_off = if !full && side == PageSide::Right {
                trim_w
            } else {
                0.0
            };
            let frac = |r: lumaprint_geom::RectMm| {
                json!([
                    (r.x_mm - x_off) / width,
                    r.y_mm / trim_h,
                    r.width_mm / width,
                    r.height_mm / trim_h
                ])
            };
            let frames = layout_frames(t, cols, rows, side);
            let images: Vec<Value> = frames
                .images
                .iter()
                .map(|(grid, bleed)| {
                    frac(project_grid_rect_mm(*grid, *bleed, g, margins, cols, rows))
                })
                .collect();
            let texts: Vec<Value> = frames
                .texts
                .iter()
                .map(|grid| {
                    frac(project_grid_rect_mm(
                        *grid,
                        BleedEdges::NONE,
                        g,
                        margins,
                        cols,
                        rows,
                    ))
                })
                .collect();
            let selected = current.as_deref() == Some(t.id()) && (!full || both);
            json!({
                "id": t.id(),
                "name": layout_name(t),
                "spread": full,
                "aspect": width / trim_h,
                "images": images,
                "texts": texts,
                "selected": selected,
            })
        })
        .collect();
    json!({
        "page_title": format!("{} {page_no} ({side_label})", tr!("Page")),
        "templates": templates,
        "spread_allowed": spread_allowed,
        "margins": p.default_margins,
    })
}

// ---------------------------------------------------------------------- text styles, fonts

/// Shown name of a style: the built-in styles in the UI language until renamed.
#[must_use]
pub fn style_label(style: &TextFormatStyle) -> String {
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
#[must_use]
pub fn new_style_name(styles: &[TextFormatStyle]) -> String {
    (1..)
        .map(|n| tr!("Style {n}", n = n))
        .find(|name| !styles.iter().any(|s| style_label(s) == *name))
        .unwrap_or_default()
}

/// Name of a width (1 ultra-condensed … 5 normal … 9 ultra-expanded).
fn stretch_label(stretch: u16) -> &'static str {
    match stretch {
        0 | 1 => tr!("Ultra-condensed"),
        2 => tr!("Extra-condensed"),
        3 => tr!("Condensed"),
        4 => tr!("Semi-condensed"),
        5 => tr!("Normal width"),
        6 => tr!("Semi-expanded"),
        7 => tr!("Expanded"),
        8 => tr!("Extra-expanded"),
        _ => tr!("Ultra-expanded"),
    }
}

/// Shown name of a font family (the system defaults by role).
#[must_use]
pub fn family_label(family: &str) -> String {
    match family.trim().to_lowercase().as_str() {
        "" | "sans" => tr!("Sans-serif (system)").to_string(),
        "serif" => tr!("Serif (system)").to_string(),
        "mono" | "monospace" => tr!("Monospace (system)").to_string(),
        _ => family.to_string(),
    }
}

/// Installed font families, read once.
fn families() -> &'static [String] {
    static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
    FAMILIES.get_or_init(lumaprint_text::font_families)
}

/// Cuts of `family`, read once per family.
pub(crate) fn faces(family: &str) -> Vec<FontFace> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static FACES: OnceLock<Mutex<HashMap<String, Vec<FontFace>>>> = OnceLock::new();
    let mut map = FACES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.entry(family.to_lowercase())
        .or_insert_with(|| lumaprint_text::font_faces(family))
        .clone()
}

/// Font list: recently used first, then the system defaults and all installed families.
#[must_use]
pub fn fonts(ctrl: &Controller) -> Value {
    let entry = |f: &str| json!({ "family": f, "label": family_label(f) });
    let mut all = vec![entry("Sans"), entry("Serif"), entry("Mono")];
    all.extend(families().iter().map(|f| entry(f)));
    json!({
        "recent": ctrl.settings.recent_fonts.iter().map(|f| entry(f)).collect::<Vec<_>>(),
        "all": all,
        "recent_heading": tr!("Recently used"),
        "all_heading": tr!("All fonts"),
    })
}

/// A format with its cut choices: weights at the current width (named as the font names them),
/// widths, and whether *bold* / *italic* exist.
#[must_use]
pub fn format_json(format: &TextSlotFormat, fitted_size_pt: Option<f32>) -> Value {
    let cuts = faces(&format.font_family);
    let current = lumaprint_text::nearest_face(
        &cuts,
        format.font_weight,
        format.italic,
        format.font_stretch,
    )
    .cloned();
    let (weights, stretches, bold, italic) = current.as_ref().map_or_else(
        || (Vec::new(), Vec::new(), Value::Null, Value::Null),
        |c| {
            let mut ws: Vec<u16> = cuts
                .iter()
                .filter(|x| x.stretch == c.stretch)
                .map(|x| x.weight)
                .collect();
            ws.sort_unstable();
            ws.dedup();
            let weights: Vec<Value> = ws
                .into_iter()
                .map(|w| {
                    let name = cuts
                        .iter()
                        .find(|x| x.weight == w && x.stretch == 5 && !x.italic)
                        .map_or_else(
                            || lumaprint_text::weight_name(w).to_string(),
                            |x| x.name.clone(),
                        );
                    json!({ "weight": w, "name": name })
                })
                .collect();
            let mut ss: Vec<u16> = cuts.iter().map(|x| x.stretch).collect();
            ss.sort_unstable();
            ss.dedup();
            let stretches: Vec<Value> = ss
                .into_iter()
                .map(|s| json!({ "stretch": s, "label": stretch_label(s) }))
                .collect();
            let is_bold = c.weight >= 600;
            let bold_cut = lumaprint_text::nearest_face(
                &cuts,
                if is_bold { 400 } else { 700 },
                c.italic,
                c.stretch,
            )
            .filter(|x| x.stretch == c.stretch && (x.weight >= 600) != is_bold);
            let italic_cut = lumaprint_text::nearest_face(&cuts, c.weight, !c.italic, c.stretch)
                .filter(|x| x.italic != c.italic && x.stretch == c.stretch);
            (
                weights,
                stretches,
                json!({ "on": is_bold, "enabled": bold_cut.is_some() }),
                json!({ "on": c.italic, "enabled": italic_cut.is_some() }),
            )
        },
    );
    json!({
        "format": format,
        "family_label": family_label(&format.font_family),
        "fitted_size_pt": fitted_size_pt,
        "weight": current.as_ref().map(|c| c.weight),
        "stretch": current.as_ref().map(|c| c.stretch),
        "weights": weights,
        "stretches": stretches,
        "bold": bold,
        "italic": italic,
    })
}

/// The styles of the project for the layout dock: list with use counts, the chosen one with
/// its format.
#[must_use]
pub fn styles(ctrl: &Controller) -> Value {
    let p = &ctrl.session.project;
    let list: Vec<Value> = p
        .text_styles
        .iter()
        .map(|style| {
            let uses = p
                .spreads
                .iter()
                .flat_map(|s| &s.text_slots)
                .filter(|t| t.style == Some(style.id))
                .count();
            json!({
                "id": style.id.0,
                "label": style_label(style),
                "uses": uses,
                "selected": ctrl.selected_style == Some(style.id),
            })
        })
        .collect();
    let selected = ctrl
        .selected_style
        .and_then(|id| p.text_style(id))
        .map(|s| {
            json!({
                "id": s.id.0,
                "label": style_label(s),
                "format": format_json(&s.format, None),
            })
        });
    json!({
        "styles": list,
        "selected": selected,
        "can_delete": selected.is_some() && p.text_styles.len() > 1,
    })
}

/// Format bar of the edited text frame: style (deviating: *+*), format and cuts.
#[must_use]
pub fn text_bar(ctrl: &Controller) -> Value {
    let Some(slot) = ctrl.editing_text_slot() else {
        return Value::Null;
    };
    let p = &ctrl.session.project;
    let fitted = slot
        .auto_fit
        .then(|| {
            ctrl.text_rect_mm(slot.id).map(|r| {
                lumazine_render::text_style(slot, (r.width_mm as f32, r.height_mm as f32)).size_pt
            })
        })
        .flatten();
    let current = slot.style.and_then(|id| p.text_style(id));
    let deviates = p.text_slot_deviates(slot);
    let mut label = current.map_or_else(|| "—".to_string(), style_label);
    if deviates {
        label.push_str(" +");
    }
    json!({
        "slot": slot.id.0,
        "visible": slot.visible,
        "style": {
            "id": slot.style.map(|s| s.0),
            "label": label,
            "deviates": deviates && current.is_some(),
        },
        "styles": p.text_styles.iter().map(|s| json!({ "id": s.id.0, "label": style_label(s) })).collect::<Vec<_>>(),
        "format": format_json(&slot.format(), fitted),
    })
}

/// Id of the style named `label` (for tests and scripts).
#[must_use]
pub fn style_by_label(ctrl: &Controller, label: &str) -> Option<TextStyleId> {
    ctrl.session
        .project
        .text_styles
        .iter()
        .find(|s| style_label(s) == label)
        .map(|s| s.id)
}

// ---------------------------------------------------------------------- settings: Output

/// Name of a rendering intent.
#[must_use]
pub fn intent_label(intent: RenderingIntent) -> &'static str {
    match intent {
        RenderingIntent::Perceptual => tr!("Perceptual"),
        RenderingIntent::RelativeColorimetric => tr!("Relative colorimetric"),
        RenderingIntent::Saturation => tr!("Saturation"),
        RenderingIntent::AbsoluteColorimetric => tr!("Absolute colorimetric"),
    }
}

fn paper_json(paper: &PaperProfile) -> Value {
    json!({
        "icc": paper.icc_profile_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
        "icc_label": paper
            .icc_profile_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(|| tr!("None (Driver)").to_string(), |n| n.to_string_lossy().into_owned()),
        "intent": paper.rendering_intent,
        "intents": RenderingIntent::ALL.iter().map(|i| json!({ "key": i, "label": intent_label(*i) })).collect::<Vec<_>>(),
    })
}

/// Paper size shown instead of the size choice: the sheet's size (and *borderless*).
fn fixed_paper(ctrl: &Controller, paper: &PaperProfile) -> String {
    let size = ctrl
        .session
        .sheet_page_size(paper)
        .map_or_else(|| paper.cups_page_size.clone(), |(_, label)| label);
    if ctrl.session.project.geometry.printer_margin_mm <= 0.01 {
        format!("{size} · {}", tr!("borderless"))
    } else {
        size
    }
}

/// The paper of the inner sheets or of the cover.
pub(crate) fn paper(ctrl: &Controller, cover: bool) -> Option<&PaperProfile> {
    let ps = &ctrl.session.project.print_setup;
    if cover {
        ps.cover_paper.as_ref()
    } else {
        Some(&ps.inner_paper)
    }
}

/// Printer section of a paper: `{printer}`, the shared printer view of LumaPrint with the
/// sheet's size (the model of the printer panel).
#[must_use]
pub fn printer(ctrl: &Controller, cover: bool) -> Value {
    let Some(paper) = paper(ctrl, cover) else {
        return Value::Null;
    };
    let settings = paper.printer_settings();
    let fixed = fixed_paper(ctrl, paper);
    let view = lumaprint_printer_view::PrinterView {
        settings: &settings,
        printers: &ctrl.session.printers,
        custom_media: &[],
        fixed_paper: Some(&fixed),
    };
    // The panel model of kde/common's PrinterPanel (only its printer part).
    json!({ "printer": lumaprint_printer_view::view(&view) })
}

/// Settings tab *Output*: papers, duplex, print passes and their status.
#[must_use]
pub fn output(ctrl: &Controller) -> Value {
    let ps = &ctrl.session.project.print_setup;
    let (x, y) = ctrl.session.duplex_offset_for(&ps.inner_paper);
    let passes: Vec<Value> = build_print_passes(&ctrl.session.project)
        .map(|passes| {
            passes
                .into_iter()
                .map(|pass| {
                    let label = pass_label(pass.kind);
                    json!({
                        "kind": pass.kind,
                        "label": format!("{label} ({})", pass.sheet_sides.len()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "inner_title": if ps.cover_paper.is_some() { tr!("Inner paper") } else { tr!("Paper") },
        "inner": paper_json(&ps.inner_paper),
        "cover": ps.cover_paper.as_ref().map(paper_json),
        "duplex_offset": localize_decimal(format!("X {x:+.1} mm · Y {y:+.1} mm")),
        "duplex_flip": ps.duplex_flip,
        "reverse_back": ps.reverse_back_pass_order,
        "passes": passes,
        "status": ctrl.print_status.as_ref().map(|(t, failed)| json!({ "text": t, "failed": failed })),
    })
}

/// Label of a print pass.
#[must_use]
pub fn pass_label(kind: PrintPassKind) -> &'static str {
    match kind {
        PrintPassKind::CoverFront => tr!("1. Print Cover Front"),
        PrintPassKind::CoverBack => tr!("2. Print Cover Back"),
        PrintPassKind::InnerFronts => tr!("3. Print Inner Fronts"),
        PrintPassKind::InnerBacks => tr!("4. Print Inner Backs"),
    }
}

/// The duplex calibration dialog.
#[must_use]
pub fn calibration(ctrl: &Controller) -> Value {
    let ps = &ctrl.session.project.print_setup;
    let has_cover = ps.cover_paper.is_some();
    let cover = ctrl.calibration_cover && has_cover;
    let paper = ps.paper_for_sheet(cover);
    let (printer, size) = ctrl.session.duplex_offset_key(paper);
    let printer_label = ctrl
        .session
        .printers
        .iter()
        .find(|p| p.queue_name == printer)
        .map_or_else(|| printer.clone(), |p| p.display_name.clone());
    let size_label = ctrl
        .session
        .sheet_page_size(paper)
        .map_or_else(|| size.clone(), |(_, label)| label);
    let offset = ctrl.session.duplex_offset_for(paper);
    let can_print = !printer.trim().is_empty();
    json!({
        "has_cover": has_cover,
        "cover": cover,
        "printer": if can_print { printer_label } else { tr!("None").to_string() },
        "paper_size": size_label,
        "flip": match ps.duplex_flip {
            lumazine_doc::DuplexFlip::ShortEdge => tr!("Short Edge"),
            lumazine_doc::DuplexFlip::LongEdge => tr!("Long Edge (180°)"),
        },
        "offset": [offset.0, offset.1],
        "can_print": can_print,
        "status": ctrl.calibration_status.as_ref().map(|(t, failed)| json!({ "text": t, "failed": failed })),
        "saved": ctrl.settings.duplex_offsets.iter().map(|o| json!({
            "printer": o.printer,
            "paper_size": o.paper_size,
            "offset": [o.offset_mm.0, o.offset_mm.1],
        })).collect::<Vec<_>>(),
    })
}

/// Labels of the display colour spaces (for the screen calibration and status).
#[must_use]
pub fn display_spaces() -> Value {
    WorkingColorSpace::ALL
        .iter()
        .map(|s| json!({ "key": s, "label": s.name() }))
        .collect()
}

/// Grid style names (View → Grid view).
#[must_use]
pub fn grid_styles() -> Value {
    json!([
        { "key": GridViewStyle::Blocks, "label": tr!("Blocks") },
        { "key": GridViewStyle::DashedLines, "label": tr!("Dashed lines (guides)") },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SharedSettings;

    #[test]
    fn every_query_answers() {
        let mut c = Controller::with_settings(SharedSettings::default());
        for name in [
            "state",
            "pool",
            "spreads",
            "sheets",
            "overlay",
            "format",
            "layout",
            "styles",
            "output",
            "printer.inner",
            "calibration",
            "fonts",
        ] {
            assert!(!query(&c, name, &Value::Null).is_null(), "{name}");
        }
        assert!(query(&c, "text_bar", &Value::Null).is_null());
        assert!(query(&c, "printer.cover", &Value::Null).is_null());
        c.select_spread(1);
        let slot = c.session.project.spreads[1].image_slots[0].id;
        c.turn_into_text_frame(slot, "Hi".into());
        let bar = query(&c, "text_bar", &Value::Null);
        assert_eq!(bar["slot"], slot.0);
        assert!(bar["format"]["format"]["font_size_pt"].is_number());
    }

    #[test]
    fn sheet_list_captions() {
        let c = Controller::with_settings(SharedSettings::default());
        let s = spreads(&c);
        let cards = s["cards"].as_array().unwrap();
        assert!(cards[0]["caption"].as_str().unwrap().starts_with("Cover ["));
        assert!(
            cards
                .iter()
                .any(|c| c["caption"].as_str().unwrap().starts_with('★'))
        );
        assert_eq!(
            sheets(&c).as_array().unwrap().len(),
            c.session.project.page_count / 2
        );
    }

    #[test]
    fn sheet_list_reports_the_visible_photo_of_a_frame() {
        use crate::controller::{DragPayload, DropTarget};
        let mut c = Controller::with_settings(SharedSettings::default());
        // A very wide photo fitted into a frame leaves white above and below it.
        let id = c.session.project.photo_pool.add_asset(
            std::path::PathBuf::from("wide.jpg"),
            400,
            100,
            WorkingColorSpace::Srgb,
            String::new(),
        );
        let buf = lumaprint_color::ImageBuffer16::new_solid(
            400,
            100,
            lumaprint_color::Rgb16::new(0, 0, 0),
        )
        .unwrap();
        c.session
            .loaded_images
            .insert(id, (buf, WorkingColorSpace::Srgb));
        let slot = c.session.project.spreads[1].image_slots[0].id;
        c.drop_payload(
            DragPayload::PoolImage(id),
            DropTarget::Frame { spread: 1, slot },
        );
        if let Some(s) = c.session.project.spreads[1].find_image_slot_mut(slot) {
            s.fit = lumazine_doc::ImageFit::Fit;
        }
        let card = &spreads(&c)["cards"][1];
        let entry = card["slots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["slot"] == slot.0)
            .unwrap();
        assert_eq!(entry["asset"], id.0);
        let r: Vec<f64> = entry["rect"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let p: Vec<f64> = entry["photo"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert!(
            p[3] < r[3] - 1e-6,
            "a fitted wide photo is lower than its frame"
        );
        assert!(p[1] >= r[1] && p[1] + p[3] <= r[1] + r[3] + 1e-9);
    }

    #[test]
    fn layouts_offer_spread_layouts_only_where_allowed() {
        let mut c = Controller::with_settings(SharedSettings::default());
        c.select_spread(1);
        let l = layout_tab(&c);
        let spread_allowed = l["spread_allowed"].as_bool().unwrap();
        let any_spread = l["templates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["spread"] == true);
        assert_eq!(spread_allowed, any_spread);
    }
}
