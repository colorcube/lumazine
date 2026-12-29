//! Named operations of a native shell: `op(name, args)` changes the model and answers with a
//! JSON value (mostly null; pointer events answer what the shell must do next).

use crate::canvas::{DragStart, Modifiers};
use crate::controller::{CanvasMode, Controller, DragPayload, DropTarget};
use crate::settings::GridViewStyle;
use crate::text::TextKey;
use crate::vm::{self, FORMAT_PRESETS, new_style_name};
use lumaprint_geom::SizeMm;
use lumaprint_i18n::tr;
use lumazine_doc::{
    AssetId, DuplexFlip, GutterRule, ImageFit, MarkMode, PageMarginsMm, SlotId, TextSlotFormat,
    TextStyleId, ZineGeometry,
};
use lumazine_engine::ZineCommand;
use lumazine_grid::{BuiltinTemplate, PageSide};
use lumazine_impose::{PrintPassKind, SheetSide};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;

fn get<T: DeserializeOwned>(args: &Value, key: &str) -> Option<T> {
    args.get(key)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}

fn num(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn pos(args: &Value) -> (f64, f64) {
    (num(args, "x").unwrap_or(0.0), num(args, "y").unwrap_or(0.0))
}

fn mods(args: &Value) -> Modifiers {
    Modifiers {
        shift: flag(args, "shift"),
        alt: flag(args, "alt"),
        ctrl: flag(args, "ctrl"),
    }
}

fn slot(args: &Value) -> Option<SlotId> {
    args.get("slot").and_then(Value::as_u64).map(SlotId)
}

fn asset(args: &Value) -> Option<AssetId> {
    args.get("id").and_then(Value::as_u64).map(AssetId)
}

fn paths(args: &Value) -> Vec<PathBuf> {
    args.get("paths")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

/// `base` with the keys of `patch` replaced (a partial change of a serde struct).
fn patched<T: serde::Serialize + DeserializeOwned>(base: &T, patch: &Value) -> Option<T> {
    let mut v = serde_json::to_value(base).ok()?;
    if let (Some(obj), Some(p)) = (v.as_object_mut(), patch.as_object()) {
        for (k, val) in p {
            obj.insert(k.clone(), val.clone());
        }
    }
    serde_json::from_value(v).ok()
}

/// A format change from the format bar or the style editor: `{patch}` (fields of
/// `TextSlotFormat`), or `{bold: true}`, `{italic: true}`, `{cut: {weight, italic, stretch}}`.
/// Choosing a family keeps the nearest cut and is remembered as a recent font.
fn changed_format(
    ctrl: &mut Controller,
    base: &TextSlotFormat,
    args: &Value,
) -> Option<TextSlotFormat> {
    let mut f = if let Some(patch) = args.get("patch") {
        patched(base, patch)?
    } else {
        base.clone()
    };
    let cuts = vm::faces(&f.font_family);
    let current =
        lumaprint_text::nearest_face(&cuts, f.font_weight, f.italic, f.font_stretch).cloned();
    let take = |f: &mut TextSlotFormat, w: u16, i: bool, s: u16| {
        if let Some(c) = lumaprint_text::nearest_face(&cuts, w, i, s) {
            f.font_weight = c.weight;
            f.italic = c.italic;
            f.font_stretch = c.stretch;
        }
    };
    if let Some(c) = &current {
        if flag(args, "bold") {
            let bold = c.weight >= 600;
            if let Some(t) = lumaprint_text::nearest_face(
                &cuts,
                if bold { 400 } else { 700 },
                c.italic,
                c.stretch,
            )
            .filter(|t| t.stretch == c.stretch && (t.weight >= 600) != bold)
            .cloned()
            {
                take(&mut f, t.weight, t.italic, t.stretch);
            }
        }
        if flag(args, "italic")
            && let Some(t) = lumaprint_text::nearest_face(&cuts, c.weight, !c.italic, c.stretch)
                .filter(|t| t.italic != c.italic && t.stretch == c.stretch)
                .cloned()
        {
            take(&mut f, t.weight, t.italic, t.stretch);
        }
    }
    if let Some(cut) = args.get("cut") {
        let w = get(cut, "weight").unwrap_or(f.font_weight);
        let i = get(cut, "italic").unwrap_or(f.italic);
        let s = get(cut, "stretch").unwrap_or(f.font_stretch);
        take(&mut f, w, i, s);
    }
    if f.font_family != base.font_family {
        let (w, i, st) = (f.font_weight, f.italic, f.font_stretch);
        take(&mut f, w, i, st);
        let family = f.font_family.clone();
        let recent = &mut ctrl.settings.recent_fonts;
        recent.retain(|x| !x.eq_ignore_ascii_case(&family));
        recent.insert(0, family);
        recent.truncate(6);
        ctrl.save_settings();
    }
    (f != *base).then_some(f)
}

/// Runs operation `name`. Unknown names answer `{"error": "unknown op"}`.
pub fn op(ctrl: &mut Controller, name: &str, args: &Value) -> Value {
    let spread = ctrl.active_spread;
    match name {
        // ------------------------------------------------------------ files
        "new" => ctrl.new_project(),
        "open" => {
            let ok = get::<PathBuf>(args, "path").is_some_and(|p| ctrl.open(&p));
            return json!(ok);
        }
        "save" => {
            let path: Option<PathBuf> = get(args, "path");
            return json!(ctrl.save(path.as_deref()));
        }
        "import" => {
            let ids = ctrl.import_photos(&paths(args));
            return json!(ids.len());
        }
        "export_sheets" => {
            let ok = get::<PathBuf>(args, "dir").is_some_and(|d| ctrl.export_sheets(&d));
            return json!(ok);
        }
        "clear_recent" => ctrl.clear_recent_projects(),

        // ------------------------------------------------------------ edit
        "undo" => return json!(ctrl.undo()),
        "redo" => return json!(ctrl.redo()),
        "delete_selection" => ctrl.delete_selection(),
        "gesture.begin" => ctrl.begin_gesture(),
        "gesture.end" => ctrl.end_gesture(),

        // ------------------------------------------------------------ view
        "mode" => {
            let mode = get(args, "mode").unwrap_or(CanvasMode::Spread);
            ctrl.set_mode(mode);
        }
        "select_spread" => ctrl.select_spread(get(args, "index").unwrap_or(0)),
        "select_sheet" => ctrl.select_sheet(
            get(args, "sheet").unwrap_or(0),
            get(args, "side").unwrap_or(SheetSide::Front),
        ),
        "active_side" => {
            ctrl.active_side = get(args, "side").unwrap_or(PageSide::Right);
            ctrl.touch();
        }
        "toggle" => {
            match args.get("what").and_then(Value::as_str) {
                Some("guides") => ctrl.show_guides = !ctrl.show_guides,
                Some("grid") => ctrl.show_grid = !ctrl.show_grid,
                Some("rulers") => ctrl.show_rulers = !ctrl.show_rulers,
                _ => {}
            }
            ctrl.touch();
        }
        "backdrop" => {
            if let Some(tone) = get(args, "tone") {
                ctrl.set_canvas_backdrop(tone);
            }
        }
        "grid_style" => ctrl.set_grid_style(get(args, "style").unwrap_or(GridViewStyle::Blocks)),
        "default_fit" => ctrl.set_default_fit(get(args, "fit").unwrap_or(ImageFit::Fit)),
        "screen_px_per_mm" => {
            ctrl.settings.screen_pixels_per_mm = num(args, "value").map(|v| v as f32);
            ctrl.save_settings();
            ctrl.touch();
        }
        "softproof" => {
            let sp = &mut ctrl.session.project.print_setup.softproof;
            if let Some(v) = get(args, "enabled") {
                sp.enabled = v;
            }
            if let Some(v) = get(args, "paper_white") {
                sp.simulate_paper_white = v;
            }
            if let Some(v) = get(args, "gamut_warning") {
                sp.gamut_warning = v;
            }
            if let Some(v) = get(args, "light") {
                sp.viewing_light = v;
            }
            ctrl.touch();
        }
        "display_space" => {
            if let Some(space) = get(args, "space") {
                ctrl.set_display_space(space);
            }
        }

        // ------------------------------------------------------------ pages
        "add_pages" => {
            ctrl.exec(ZineCommand::AddPages4);
        }
        "remove_pages" => {
            ctrl.exec(ZineCommand::RemovePages4);
        }
        "move_spread" => {
            if let (Some(from), Some(to)) = (get::<usize>(args, "from"), get::<usize>(args, "to")) {
                ctrl.move_spread(from, to);
            }
        }
        "distribute" => {
            ctrl.exec(ZineCommand::AutoDistributePoolImages {
                only_unassigned: true,
            });
        }

        // ------------------------------------------------------------ image of the selected frame
        "image" => {
            let Some(slot) = ctrl.selected_photo_slot() else {
                return Value::Null;
            };
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            let reset = |v: &mut lumazine_doc::ImageSlot, fit: ImageFit| {
                v.fit = fit;
                v.pan_x = 0.0;
                v.pan_y = 0.0;
                v.zoom = 1.0;
            };
            match action {
                "fit" => {
                    ctrl.set_slot_view(spread, &slot, |v| reset(v, ImageFit::Fit));
                }
                "fill" => {
                    ctrl.set_slot_view(spread, &slot, |v| reset(v, ImageFit::Fill));
                }
                "rotate_left" => {
                    ctrl.set_slot_view(spread, &slot, |v| {
                        v.rotation_quarter_turns = (v.rotation_quarter_turns + 3) % 4;
                    });
                }
                "rotate_right" => {
                    ctrl.set_slot_view(spread, &slot, |v| {
                        v.rotation_quarter_turns = (v.rotation_quarter_turns + 1) % 4;
                    });
                }
                "flip_h" => {
                    ctrl.set_slot_view(spread, &slot, |v| v.flip_horizontal = !v.flip_horizontal);
                }
                "flip_v" => {
                    ctrl.set_slot_view(spread, &slot, |v| v.flip_vertical = !v.flip_vertical);
                }
                "remove" => {
                    ctrl.exec(ZineCommand::AssignPhoto {
                        spread_index: spread,
                        slot_id: slot.id,
                        asset_id: None,
                    });
                }
                "align" => {
                    if let Some(align) =
                        patched(&slot.align, args.get("align").unwrap_or(&Value::Null))
                    {
                        ctrl.exec(ZineCommand::SetSlotAlign {
                            spread_index: spread,
                            slot_id: slot.id,
                            align,
                        });
                    }
                }
                "section" => {
                    let zoom = num(args, "zoom");
                    let px = num(args, "pan_x");
                    let py = num(args, "pan_y");
                    ctrl.set_slot_view(spread, &slot, |v| {
                        if let Some(z) = zoom {
                            v.zoom = z.clamp(1.0, 8.0) as f32;
                        }
                        if let Some(x) = px {
                            v.pan_x = x.clamp(-1.0, 1.0) as f32;
                        }
                        if let Some(y) = py {
                            v.pan_y = y.clamp(-1.0, 1.0) as f32;
                        }
                    });
                }
                _ => {}
            }
        }
        "all_images" => match args.get("action").and_then(Value::as_str) {
            Some("fit") => {
                ctrl.exec(ZineCommand::SetAllPhotosFit(ImageFit::Fit));
            }
            Some("fill") => {
                ctrl.exec(ZineCommand::SetAllPhotosFit(ImageFit::Fill));
            }
            Some("remove") => {
                ctrl.exec(ZineCommand::RemoveAllPhotosFromFrames);
                ctrl.selected_slot = None;
            }
            _ => {}
        },

        // ------------------------------------------------------------ frames
        "select_slot" => ctrl.select_slot(slot(args)),
        "edit_text" => {
            if let Some(s) = slot(args) {
                ctrl.edit_text(s);
            }
        }
        "end_text" => {
            ctrl.editing_text = None;
            ctrl.touch();
        }
        "delete_frame" => {
            if let Some(s) = slot(args) {
                ctrl.delete_frame(s);
            }
        }
        "to_text_frame" => {
            if let Some(s) = slot(args) {
                ctrl.turn_into_text_frame(s, String::new());
            }
        }
        "to_image_frame" => {
            if let Some(s) = slot(args) {
                ctrl.turn_into_image_frame(s);
            }
        }
        "toggle_text_visible" => {
            if let Some(s) = slot(args) {
                ctrl.toggle_text_visible(s);
            }
        }

        // ------------------------------------------------------------ pool
        "pool.select" => {
            ctrl.selected_pool_asset = asset(args);
            ctrl.touch();
        }
        "pool.place" => {
            if let Some(id) = asset(args) {
                ctrl.place_pool_asset_on_spread(spread, id);
            }
        }
        "pool.transform" => {
            if let Some(id) = asset(args) {
                ctrl.transform_asset(
                    id,
                    get(args, "turns").unwrap_or(0),
                    flag(args, "flip_h"),
                    flag(args, "flip_v"),
                );
            }
        }
        "pool.remove" => {
            if let Some(id) = asset(args) {
                ctrl.remove_asset(id);
            }
        }
        "pool.unused_only" => {
            ctrl.pool_unused_only = flag(args, "on");
            ctrl.touch();
        }

        // ------------------------------------------------------------ drag and drop
        "drop" => {
            if let (Some(payload), Some(target)) = (
                get::<DragPayload>(args, "payload"),
                get::<DropTarget>(args, "target"),
            ) {
                ctrl.drop_payload(payload, target);
            }
        }
        "drop_files" => {
            let target = get::<DropTarget>(args, "target").and_then(|t| match t {
                DropTarget::Frame { spread, slot } => Some((spread, slot)),
                _ => None,
            });
            ctrl.drop_files(&paths(args), target);
        }

        // ------------------------------------------------------------ canvas pointer
        "canvas.hover" => {
            let mpp = num(args, "mm_per_px").unwrap_or(0.25);
            let p = pos(args);
            return json!({
                "cursor": ctrl.hover_cursor(p, mods(args), mpp),
                "handle": ctrl.hovered_handle(p, mpp).is_some(),
            });
        }
        "canvas.click" => ctrl.click(
            pos(args),
            mods(args),
            num(args, "mm_per_px").unwrap_or(0.25),
        ),
        "canvas.double_click" => ctrl.double_click(pos(args)),
        "canvas.drag_start" => {
            return match ctrl.drag_start(
                pos(args),
                mods(args),
                num(args, "mm_per_px").unwrap_or(0.25),
            ) {
                DragStart::None => json!({ "kind": "none" }),
                DragStart::Internal { cursor } => json!({ "kind": "internal", "cursor": cursor }),
                DragStart::DragAndDrop(payload) => json!({ "kind": "dnd", "payload": payload }),
            };
        }
        "canvas.drag_move" => ctrl.drag_move(pos(args)),
        "canvas.drag_end" => ctrl.drag_end(),
        "canvas.wheel" => {
            return json!(ctrl.wheel(pos(args), num(args, "steps").unwrap_or(0.0), mods(args)));
        }
        "canvas.context" => return ctrl.context_at(pos(args)),
        "canvas.frame_at" => {
            return json!(ctrl.frame_at(pos(args)).map(|s| s.0));
        }

        // ------------------------------------------------------------ text
        "text.input" => {
            let text = args.get("text").and_then(Value::as_str).unwrap_or("");
            return json!(ctrl.text_input(text));
        }
        "text.key" => {
            let Some(key) = args
                .get("key")
                .and_then(Value::as_str)
                .and_then(TextKey::from_name)
            else {
                return json!(false);
            };
            return json!(ctrl.text_key(key, flag(args, "word"), flag(args, "select")));
        }
        "text.copy" => return json!(ctrl.text_selection()),
        "text.cut" => return json!(ctrl.text_cut()),
        "text.paste" => {
            let text = args.get("text").and_then(Value::as_str).unwrap_or("");
            return json!(ctrl.text_input(text));
        }
        "text.format" => {
            if let Some(s) = ctrl.editing_text_slot().cloned()
                && let Some(format) = changed_format(ctrl, &s.format(), args)
            {
                ctrl.exec(ZineCommand::SetTextSlotFormat {
                    spread_index: spread,
                    slot_id: s.id,
                    format,
                });
            }
        }
        "text.style" => {
            // Assign a style, or reset the text to its style.
            if let (Some(s), Some(style)) = (
                ctrl.editing_text_slot().cloned(),
                args.get("style").and_then(Value::as_u64),
            ) {
                ctrl.exec(ZineCommand::SetTextSlotStyle {
                    spread_index: spread,
                    slot_id: s.id,
                    style: TextStyleId(style as u32),
                });
            }
        }
        "text.style_update" => {
            if let Some(s) = ctrl.editing_text_slot().cloned()
                && let Some(style) = s.style
            {
                ctrl.exec(ZineCommand::UpdateTextStyle {
                    style,
                    format: s.format(),
                });
            }
        }
        "text.style_new" => {
            if let Some(s) = ctrl.editing_text_slot().cloned() {
                let name = new_style_name(&ctrl.session.project.text_styles);
                ctrl.exec(ZineCommand::AddTextStyle {
                    name,
                    format: s.format(),
                    assign_to: Some((spread, s.id)),
                });
                ctrl.selected_style = ctrl.session.project.text_styles.last().map(|s| s.id);
            }
        }

        // ------------------------------------------------------------ styles dock
        "style.select" => {
            ctrl.selected_style = args
                .get("id")
                .and_then(Value::as_u64)
                .map(|i| TextStyleId(i as u32));
            ctrl.touch();
        }
        "style.new" => {
            let styles = ctrl.session.project.text_styles.clone();
            let format = ctrl
                .selected_style
                .and_then(|id| styles.iter().find(|s| s.id == id))
                .or_else(|| styles.first())
                .map(|s| s.format.clone())
                .unwrap_or_else(|| TextSlotFormat::for_role(lumazine_doc::TextSlotRole::Caption));
            ctrl.exec(ZineCommand::AddTextStyle {
                name: new_style_name(&styles),
                format,
                assign_to: None,
            });
            ctrl.selected_style = ctrl.session.project.text_styles.last().map(|s| s.id);
        }
        "style.delete" => {
            if let Some(id) = ctrl.selected_style
                && ctrl.session.project.text_styles.len() > 1
            {
                ctrl.exec(ZineCommand::RemoveTextStyle(id));
                ctrl.selected_style = None;
            }
        }
        "style.rename" => {
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if let Some(id) = ctrl.selected_style
                && !name.is_empty()
                && ctrl
                    .session
                    .project
                    .text_style(id)
                    .is_some_and(|s| vm::style_label(s) != name)
            {
                ctrl.exec(ZineCommand::RenameTextStyle { style: id, name });
            }
        }
        "style.format" => {
            if let Some(style) = ctrl
                .selected_style
                .and_then(|id| ctrl.session.project.text_style(id))
                .cloned()
                && let Some(format) = changed_format(ctrl, &style.format, args)
            {
                ctrl.exec(ZineCommand::UpdateTextStyle {
                    style: style.id,
                    format,
                });
            }
        }

        // ------------------------------------------------------------ settings: format
        "title" => {
            let title = args.get("title").and_then(Value::as_str).unwrap_or("");
            if title != ctrl.session.project.title {
                ctrl.exec(ZineCommand::SetTitle(title.to_string()));
            }
        }
        "preset" => {
            if let Some((_, sheet, trim, bleed)) = args
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|i| FORMAT_PRESETS.get(i as usize))
            {
                match ZineGeometry::new(
                    SizeMm {
                        width_mm: sheet.0,
                        height_mm: sheet.1,
                    },
                    SizeMm {
                        width_mm: trim.0,
                        height_mm: trim.1,
                    },
                    *bleed,
                    ctrl.session.project.geometry.printer_margin_mm,
                ) {
                    Ok(g) => {
                        ctrl.exec(ZineCommand::SetGeometry(g));
                    }
                    Err(e) => ctrl.error(e.to_string()),
                }
            }
        }
        "geometry" => {
            // {sheet_w, sheet_h, trim_w, trim_h, bleed, printer_margin} (any subset)
            let g = ctrl.session.project.geometry.clone();
            let mut next = g.clone();
            if let Some(v) = num(args, "sheet_w") {
                next.sheet_size.width_mm = v.clamp(100.0, 1000.0);
            }
            if let Some(v) = num(args, "sheet_h") {
                next.sheet_size.height_mm = v.clamp(100.0, 1000.0);
            }
            if let Some(v) = num(args, "trim_w") {
                next.trim_size.width_mm = v.clamp(50.0, 500.0);
            }
            if let Some(v) = num(args, "trim_h") {
                next.trim_size.height_mm = v.clamp(50.0, 500.0);
            }
            if let Some(v) = num(args, "bleed") {
                next.bleed_mm = v.clamp(0.0, 15.0);
            }
            if let Some(v) = num(args, "printer_margin") {
                next.printer_margin_mm = v.clamp(0.0, 20.0);
            }
            if next != g {
                ctrl.exec(ZineCommand::SetGeometry(next));
            }
        }
        "mark_mode" => {
            if let Some(m) = get::<MarkMode>(args, "mode") {
                ctrl.exec(ZineCommand::SetMarkMode(m));
            }
        }
        "gutter_rule" => {
            if let Some(r) = get::<GutterRule>(args, "rule") {
                ctrl.exec(ZineCommand::SetGutterRule(r));
            }
        }

        // ------------------------------------------------------------ settings: layout
        "template" => {
            if let Some(template) = args
                .get("id")
                .and_then(Value::as_str)
                .and_then(BuiltinTemplate::from_id)
            {
                if template.is_full_spread() {
                    ctrl.exec(ZineCommand::ApplySpreadTemplate {
                        spread_index: spread,
                        template,
                    });
                } else {
                    ctrl.exec(ZineCommand::ApplyPageTemplate {
                        spread_index: spread,
                        side: ctrl.active_side,
                        template,
                    });
                }
                ctrl.select_slot(None);
            }
        }
        "margins" => {
            let m = ctrl.session.project.default_margins;
            if let Some(next) = patched::<PageMarginsMm>(&m, args)
                && next != m
            {
                ctrl.exec(ZineCommand::SetDefaultMargins(next));
            }
        }

        // ------------------------------------------------------------ settings: output
        "separate_cover" => {
            let next = flag(args, "on").then(|| lumazine_doc::PaperProfile {
                name: String::from("Cover Fine Art"),
                ..ctrl.session.project.print_setup.inner_paper.clone()
            });
            ctrl.exec(ZineCommand::SetCoverPaper(next));
        }
        "paper.inner" | "paper.cover" => {
            let cover = name == "paper.cover";
            if let Some(mut paper) = vm::paper(ctrl, cover).cloned() {
                if let Some(icc) = args.get("icc") {
                    paper.icc_profile_path = icc.as_str().map(PathBuf::from);
                }
                if let Some(intent) = get(args, "intent") {
                    paper.rendering_intent = intent;
                }
                ctrl.set_paper(cover, paper);
            }
        }
        "duplex_flip" => {
            if let Some(f) = get::<DuplexFlip>(args, "flip") {
                ctrl.session.project.print_setup.duplex_flip = f;
                ctrl.touch();
            }
        }
        "reverse_back" => {
            ctrl.session.project.print_setup.reverse_back_pass_order = flag(args, "on");
            ctrl.touch();
        }
        "print_pass" => {
            if let Some(kind) = get::<PrintPassKind>(args, "kind") {
                let label = vm::pass_label(kind);
                ctrl.print_status = Some(match ctrl.session.execute_print_pass(kind, false) {
                    Ok(jobs) => (format!("{label}: {}", jobs.join(", ")), false),
                    Err(e) => (format!("{}: {e}", tr!("Print error")), true),
                });
                ctrl.touch();
            }
        }
        "refresh_printers" => {
            ctrl.session.refresh_printers();
            ctrl.touch();
        }

        // ------------------------------------------------------------ duplex calibration
        "calibration.cover" => {
            ctrl.calibration_cover = flag(args, "on");
            ctrl.touch();
        }
        "calibration.offset" => {
            let ps = &ctrl.session.project.print_setup;
            let paper = ps
                .paper_for_sheet(ctrl.calibration_cover && ps.cover_paper.is_some())
                .clone();
            let (printer, size) = ctrl.session.duplex_offset_key(&paper);
            if !printer.trim().is_empty() {
                let cur = ctrl.session.duplex_offset_for(&paper);
                let x = num(args, "x").unwrap_or(cur.0).clamp(-10.0, 10.0);
                let y = num(args, "y").unwrap_or(cur.1).clamp(-10.0, 10.0);
                ctrl.settings.set_duplex_offset(&printer, &size, (x, y));
                ctrl.sync_duplex_offsets();
            }
        }
        "calibration.saved" => {
            if let Some(i) = args
                .get("index")
                .and_then(Value::as_u64)
                .map(|i| i as usize)
                && let Some(entry) = ctrl.settings.duplex_offsets.get_mut(i)
            {
                if flag(args, "remove") {
                    ctrl.settings.duplex_offsets.remove(i);
                } else {
                    if let Some(x) = num(args, "x") {
                        entry.offset_mm.0 = x.clamp(-10.0, 10.0);
                    }
                    if let Some(y) = num(args, "y") {
                        entry.offset_mm.1 = y.clamp(-10.0, 10.0);
                    }
                }
                ctrl.sync_duplex_offsets();
            }
        }
        "calibration.print" => {
            let is_back = flag(args, "back");
            let cover =
                ctrl.calibration_cover && ctrl.session.project.print_setup.cover_paper.is_some();
            let label = if is_back {
                tr!("Print side 2")
            } else {
                tr!("Print side 1")
            };
            ctrl.calibration_status = Some(
                match ctrl.session.print_duplex_calibration(is_back, cover, false) {
                    Ok(job) => (format!("{label}: {job}"), false),
                    Err(e) => (format!("{}: {e}", tr!("Print error")), true),
                },
            );
            ctrl.touch();
        }
        "calibration.export" => {
            if let Some(dir) = get::<PathBuf>(args, "dir") {
                ctrl.calibration_status = Some(
                    match ctrl.session.export_duplex_calibration_sheets(&dir, 360) {
                        Ok((f, _)) => (
                            tr!("Saved to {dir}", dir = f.parent().unwrap_or(&f).display()),
                            false,
                        ),
                        Err(e) => (format!("{}: {e}", tr!("Export error")), true),
                    },
                );
                ctrl.touch();
            }
        }

        _ => {
            // Printer section of a paper: `printer.inner.<op>` / `printer.cover.<op>`.
            if let Some((cover, sub)) = name
                .strip_prefix("printer.inner.")
                .map(|s| (false, s))
                .or_else(|| name.strip_prefix("printer.cover.").map(|s| (true, s)))
            {
                ctrl.printer_op(cover, sub, args);
                return Value::Null;
            }
            return json!({ "error": "unknown op" });
        }
    }
    Value::Null
}

impl Controller {
    /// Stores a changed paper of the inner sheets or the cover.
    pub fn set_paper(&mut self, cover: bool, paper: lumazine_doc::PaperProfile) {
        if cover {
            self.exec(ZineCommand::SetCoverPaper(Some(paper)));
        } else {
            self.exec(ZineCommand::SetInnerPaper(paper));
        }
    }

    /// An operation of the printer section of a paper (see `lumaprint_printer_view::parse_op`).
    pub fn printer_op(&mut self, cover: bool, name: &str, args: &Value) {
        let Some(paper) = vm::paper(self, cover).cloned() else {
            return;
        };
        let mut settings = paper.printer_settings();
        match lumaprint_printer_view::parse_op(name, args, &settings, &self.session.printers) {
            Some(Some(lumaprint_printer_view::PrinterSettingsAction::RefreshPrinters)) => {
                self.session.refresh_printers();
                self.touch();
            }
            Some(Some(action)) => {
                lumaprint_printer_view::apply(&mut settings, action, &self.session.printers);
                let mut next = paper.clone();
                next.set_printer_settings(&settings);
                if next != paper {
                    self.set_paper(cover, next);
                }
            }
            _ => {}
        }
    }

    /// The session uses the duplex offsets of the settings (and they are saved).
    pub fn sync_duplex_offsets(&mut self) {
        self.session.duplex_offsets = self.settings.duplex_offsets.clone();
        self.save_settings();
        self.touch();
    }

    /// Colour space of the screen: the canvas preview is encoded in it. Not a document change.
    pub fn set_display_space(&mut self, space: lumaprint_cms::WorkingColorSpace) {
        if self.session.project.print_setup.display_space != space {
            self.session.project.print_setup.display_space = space;
            self.keep_saved_display_space(space);
            self.touch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SharedSettings;

    fn ctrl() -> Controller {
        Controller::with_settings(SharedSettings::default())
    }

    #[test]
    fn unknown_ops_say_so() {
        let mut c = ctrl();
        assert_eq!(op(&mut c, "nonsense", &Value::Null)["error"], "unknown op");
    }

    #[test]
    fn pages_title_and_geometry() {
        let mut c = ctrl();
        let pages = c.session.project.page_count;
        op(&mut c, "add_pages", &Value::Null);
        assert_eq!(c.session.project.page_count, pages + 4);
        op(&mut c, "remove_pages", &Value::Null);
        assert_eq!(c.session.project.page_count, pages);
        op(&mut c, "title", &json!({ "title": "Zine" }));
        assert_eq!(c.session.project.title, "Zine");
        op(&mut c, "preset", &json!({ "index": 1 }));
        assert!((c.session.project.geometry.trim_size.width_mm - 148.0).abs() < 0.1);
        op(&mut c, "geometry", &json!({ "bleed": 1.5 }));
        assert!((c.session.project.geometry.bleed_mm - 1.5).abs() < 1e-9);
        let m = c.session.project.default_margins.outer_mm;
        op(&mut c, "margins", &json!({ "outer_mm": m + 1.0 }));
        assert!((c.session.project.default_margins.outer_mm - m - 1.0).abs() < 1e-6);
    }

    #[test]
    fn text_format_and_styles() {
        let mut c = ctrl();
        op(&mut c, "select_spread", &json!({ "index": 1 }));
        let slot = c.session.project.spreads[1].image_slots[0].id;
        op(&mut c, "to_text_frame", &json!({ "slot": slot.0 }));
        op(&mut c, "text.input", &json!({ "text": "Hi" }));
        op(
            &mut c,
            "text.format",
            &json!({ "patch": { "font_size_pt": 30.0 } }),
        );
        assert!((c.text_slot(slot).unwrap().font_size_pt - 30.0).abs() < 1e-6);
        let n = c.session.project.text_styles.len();
        op(&mut c, "text.style_new", &Value::Null);
        assert_eq!(c.session.project.text_styles.len(), n + 1);
        op(&mut c, "style.rename", &json!({ "name": "Big" }));
        assert!(vm::style_by_label(&c, "Big").is_some());
        op(
            &mut c,
            "style.format",
            &json!({ "patch": { "font_size_pt": 12.0 } }),
        );
        assert!((c.text_slot(slot).unwrap().font_size_pt - 12.0).abs() < 1e-6);
        op(&mut c, "style.delete", &Value::Null);
        assert_eq!(c.session.project.text_styles.len(), n);
    }

    #[test]
    fn canvas_ops_answer_what_to_do() {
        let mut c = ctrl();
        op(&mut c, "select_spread", &json!({ "index": 1 }));
        let r = lumazine_grid::solve_spread_layout(&c.session.project, 1)
            .unwrap()
            .image_rects[0]
            .rect_mm;
        let args = json!({ "x": r.x_mm + 5.0, "y": r.y_mm + 5.0, "mm_per_px": 0.25 });
        assert_eq!(op(&mut c, "canvas.drag_start", &args)["kind"], "internal");
        op(&mut c, "canvas.drag_end", &Value::Null);
        assert!(op(&mut c, "canvas.context", &args)["kind"] == "image");
        assert!(op(&mut c, "canvas.hover", &args)["cursor"].is_string());
    }

    #[test]
    fn calibration_offsets_go_to_the_settings() {
        let mut c = ctrl();
        c.settings.set_duplex_offset("P", "A4", (0.1, 0.2));
        op(
            &mut c,
            "calibration.saved",
            &json!({ "index": 0, "x": 0.5 }),
        );
        assert_eq!(c.session.duplex_offsets[0].offset_mm, (0.5, 0.2));
        op(
            &mut c,
            "calibration.saved",
            &json!({ "index": 0, "remove": true }),
        );
        assert!(c.session.duplex_offsets.is_empty());
    }
}
