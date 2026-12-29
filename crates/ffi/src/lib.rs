//! Panic-safe C ABI between the LumaZine shell model ([`lumazine_shell`]) and the native
//! KDE Frameworks 6 / Qt 6 shell `lumazine-kde`.
//!
//! Operations and view models cross the boundary as UTF-8 JSON strings, pixels as owned
//! buffers ([`LzImage`]). Every entry point catches panics and treats null pointers as
//! "nothing to do". Strings and images returned to C must be released with
//! [`lz_string_free`] / [`lz_image_free`].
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

pub use lumaprint_wayland_probe as wayland_probe;

use lumazine_shell::Controller;
use lumazine_shell::images::{self, Rgba};
use serde_json::{Value, json};
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Opaque handle owning the controller and its engine session.
pub struct LzShell {
    ctrl: Controller,
}

/// An owned pixel buffer: `width × height` pixels with 4 channels (`RGBA`) of
/// `bytes_per_channel` bytes (1 = 8 bit, 2 = 16 bit native endian). `data` is null when empty.
#[repr(C)]
pub struct LzImage {
    pub width: u32,
    pub height: u32,
    pub bytes_per_channel: u32,
    pub data: *mut u8,
    pub len: usize,
}

impl LzImage {
    const fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            bytes_per_channel: 0,
            data: std::ptr::null_mut(),
            len: 0,
        }
    }

    /// Takes the pixels as 64-bit words: every scanline of an RGBA image (4 or 8 bytes per
    /// pixel) then starts 8-byte aligned, which QImage needs to use the buffer without a copy.
    fn from_words(
        width: u32,
        height: u32,
        bytes_per_channel: u32,
        len: usize,
        words: Vec<u64>,
    ) -> Self {
        let boxed = words.into_boxed_slice();
        debug_assert_eq!(boxed.len(), len.div_ceil(8));
        Self {
            width,
            height,
            bytes_per_channel,
            data: Box::into_raw(boxed).cast::<u8>(),
            len,
        }
    }

    fn from_rgba8(img: Rgba<u8>) -> Self {
        let len = img.data.len();
        let words = img
            .data
            .chunks(8)
            .map(|c| {
                let mut b = [0u8; 8];
                for (dst, src) in b.iter_mut().zip(c) {
                    *dst = *src;
                }
                u64::from_ne_bytes(b)
            })
            .collect();
        Self::from_words(img.width, img.height, 1, len, words)
    }

    fn from_rgba16(img: Rgba<u16>) -> Self {
        let len = img.data.len() * 2;
        let words = img
            .data
            .chunks(4)
            .map(|c| {
                let mut b = [0u8; 8];
                for (dst, v) in b.as_chunks_mut::<2>().0.iter_mut().zip(c) {
                    *dst = v.to_ne_bytes();
                }
                u64::from_ne_bytes(b)
            })
            .collect();
        Self::from_words(img.width, img.height, 2, len, words)
    }
}

fn guard<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// Borrowed C string as `&str` (`None` for null or invalid UTF-8).
fn c_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: the caller passes a valid NUL-terminated string that outlives this call.
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

fn to_c_string(text: String) -> *mut c_char {
    let clean: String = text.chars().filter(|c| *c != '\0').collect();
    CString::new(clean).map_or(std::ptr::null_mut(), CString::into_raw)
}

fn json_arg(ptr: *const c_char) -> Value {
    c_str(ptr)
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null)
}

fn shell<'a>(handle: *mut LzShell) -> Option<&'a mut LzShell> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: the handle comes from `lz_create` and is used from one thread only.
        Some(unsafe { &mut *handle })
    }
}

fn put_image(out: *mut LzImage, img: Option<LzImage>) -> bool {
    if out.is_null() {
        return false;
    }
    let Some(img) = img else {
        return false;
    };
    // SAFETY: `out` points to an `LzImage` owned by the caller; its old pixels (if any) are
    // the caller's to free first.
    unsafe { *out = img };
    true
}

/// Creates the shell model. With `persist_settings` the settings shared with the egui shell
/// are read from and written to the user's settings file.
#[unsafe(no_mangle)]
pub extern "C" fn lz_create(persist_settings: bool) -> *mut LzShell {
    guard(std::ptr::null_mut(), || {
        lumaprint_i18n::set_language(lumaprint_i18n::Language::from_env());
        lumazine_i18n::register();
        let ctrl = Controller::new(persist_settings);
        Box::into_raw(Box::new(LzShell { ctrl }))
    })
}

/// Destroys a handle from [`lz_create`] (null is ignored).
#[unsafe(no_mangle)]
pub extern "C" fn lz_destroy(handle: *mut LzShell) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the handle comes from `lz_create` and is not used afterwards.
        drop(unsafe { Box::from_raw(handle) });
    }));
}

/// Frees a string returned by this library (null is ignored).
#[unsafe(no_mangle)]
pub extern "C" fn lz_string_free(text: *mut c_char) {
    if text.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `text` was created by `CString::into_raw` in this library.
        drop(unsafe { CString::from_raw(text) });
    }));
}

/// Frees the pixels of an image filled by this library and resets it.
#[unsafe(no_mangle)]
pub extern "C" fn lz_image_free(image: *mut LzImage) {
    if image.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `image` points to an `LzImage` filled by this library.
        let img = unsafe { &mut *image };
        if !img.data.is_null() {
            // SAFETY: `data` comes from `Box::into_raw` of a boxed `[u64]` of `len.div_ceil(8)`
            // words (`LzImage::from_words`).
            drop(unsafe {
                Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                    img.data.cast::<u64>(),
                    img.len.div_ceil(8),
                ))
            });
        }
        *img = LzImage::empty();
    }));
}

/// Counter that increases with every change of the model.
#[unsafe(no_mangle)]
pub extern "C" fn lz_generation(handle: *mut LzShell) -> u64 {
    guard(0, || shell(handle).map_or(0, |s| s.ctrl.generation()))
}

/// Runs operation `name` with `args_json` (may be null); returns its answer as JSON.
#[unsafe(no_mangle)]
pub extern "C" fn lz_op(
    handle: *mut LzShell,
    name: *const c_char,
    args_json: *const c_char,
) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        let (Some(s), Some(name)) = (shell(handle), c_str(name)) else {
            return std::ptr::null_mut();
        };
        let answer = lumazine_shell::ops::op(&mut s.ctrl, name, &json_arg(args_json));
        to_c_string(answer.to_string())
    })
}

/// Answers query `name` with `args_json` (may be null) as JSON.
#[unsafe(no_mangle)]
pub extern "C" fn lz_query(
    handle: *mut LzShell,
    name: *const c_char,
    args_json: *const c_char,
) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        let (Some(s), Some(name)) = (shell(handle), c_str(name)) else {
            return std::ptr::null_mut();
        };
        let args = json_arg(args_json);
        let answer = match name {
            "notices" => serde_json::to_value(s.ctrl.take_notices()).unwrap_or(Value::Null),
            "wayland_probe" => wayland_json(),
            "display_spaces" => lumazine_shell::vm::display_spaces(),
            "grid_styles" => lumazine_shell::vm::grid_styles(),
            "render_key" => json!(render_key(&s.ctrl)),
            "canvas_size" => {
                let (w, h) = images::canvas_size_mm(&s.ctrl);
                json!([w, h])
            }
            "preview_dpi" => json!(images::preview_dpi_for(
                args.get("px_per_mm").and_then(Value::as_f64).unwrap_or(4.0)
            )),
            _ => lumazine_shell::vm::query(&s.ctrl, name, &args),
        };
        to_c_string(answer.to_string())
    })
}

/// 16-bit RGBA preview of the canvas (spread without text, or print sheet side) at `dpi`, in
/// the display colour space.
#[unsafe(no_mangle)]
pub extern "C" fn lz_render_canvas(handle: *mut LzShell, dpi: u32, out: *mut LzImage) -> bool {
    guard(false, || {
        let Some(s) = shell(handle) else {
            return false;
        };
        put_image(
            out,
            images::canvas_preview(&s.ctrl, dpi).map(LzImage::from_rgba16),
        )
    })
}

/// 8-bit sRGB RGBA thumbnail of spread `index` for the sheet list.
#[unsafe(no_mangle)]
pub extern "C" fn lz_spread_thumbnail(
    handle: *mut LzShell,
    index: u32,
    long_px: u32,
    out: *mut LzImage,
) -> bool {
    guard(false, || {
        let Some(s) = shell(handle) else {
            return false;
        };
        put_image(
            out,
            images::spread_thumbnail(&s.ctrl, index as usize, long_px).map(LzImage::from_rgba8),
        )
    })
}

/// 8-bit sRGB RGBA thumbnail of pool photo `id`.
#[unsafe(no_mangle)]
pub extern "C" fn lz_pool_thumbnail(
    handle: *mut LzShell,
    id: u64,
    max_w: u32,
    max_h: u32,
    out: *mut LzImage,
) -> bool {
    guard(false, || {
        let Some(s) = shell(handle) else {
            return false;
        };
        put_image(
            out,
            images::pool_thumbnail(&s.ctrl, lumazine_shell::AssetId(id), max_w, max_h)
                .map(LzImage::from_rgba8),
        )
    })
}

/// Text frame `slot` of the active spread as 8-bit RGBA (text colour, coverage as alpha) at
/// `px_per_mm` pixels per millimetre.
#[unsafe(no_mangle)]
pub extern "C" fn lz_text_box(
    handle: *mut LzShell,
    slot: u64,
    px_per_mm: f32,
    out: *mut LzImage,
) -> bool {
    guard(false, || {
        let Some(s) = shell(handle) else {
            return false;
        };
        put_image(
            out,
            images::text_box(&s.ctrl, lumazine_shell::SlotId(slot), px_per_mm)
                .map(LzImage::from_rgba8),
        )
    })
}

/// Translation of an English UI text into the UI language.
#[unsafe(no_mangle)]
pub extern "C" fn lz_tr(english: *const c_char) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        let Some(text) = c_str(english) else {
            return std::ptr::null_mut();
        };
        to_c_string(lumaprint_i18n::tr_dyn(text))
    })
}

/// Two-letter code of the UI language (`"de"`, `"en"`).
#[unsafe(no_mangle)]
pub extern "C" fn lz_language() -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        to_c_string(lumaprint_i18n::language().code().to_string())
    })
}

/// The app version (`CARGO_PKG_VERSION`).
#[unsafe(no_mangle)]
pub extern "C" fn lz_version() -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        to_c_string(env!("CARGO_PKG_VERSION").to_string())
    })
}

/// Changes when the canvas preview must be rendered again: the project (photos, frames,
/// format, soft proof, display space) and what the canvas shows.
fn render_key(ctrl: &Controller) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&ctrl.session.project)
        .unwrap_or_default()
        .hash(&mut h);
    ctrl.session.loaded_images.len().hash(&mut h);
    serde_json::to_string(&(
        ctrl.mode,
        ctrl.active_spread,
        ctrl.active_sheet,
        ctrl.sheet_side,
    ))
    .unwrap_or_default()
    .hash(&mut h);
    format!("{:016x}", h.finish())
}

fn wayland_json() -> Value {
    let d = wayland_probe::probe_wayland_color_management();
    // No BT.2020 working space: such monitors get Display P3.
    let space = |s: wayland_probe::DisplayColorSpace| match s {
        wayland_probe::DisplayColorSpace::Srgb => "Srgb",
        wayland_probe::DisplayColorSpace::AdobeRgb1998 => "AdobeRgb1998",
        wayland_probe::DisplayColorSpace::DisplayP3
        | wayland_probe::DisplayColorSpace::Rec2020Srgb => "DisplayP3",
    };
    json!({
        "is_wayland": d.is_wayland,
        "protocol_supported": d.protocol_supported,
        "any_wide_gamut_output": d.any_wide_gamut_output,
        "detected_gamut": d.detected_gamut.name(),
        "recommended_space": space(d.recommended_space),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(
        h: *mut LzShell,
        f: extern "C" fn(*mut LzShell, *const c_char, *const c_char) -> *mut c_char,
        name: &str,
        args: &str,
    ) -> Value {
        let n = CString::new(name).unwrap();
        let a = CString::new(args).unwrap();
        let out = f(h, n.as_ptr(), a.as_ptr());
        let v = serde_json::from_str(c_str(out).unwrap_or("null")).unwrap();
        lz_string_free(out);
        v
    }

    #[test]
    fn ops_queries_and_images_cross_the_abi() {
        let h = lz_create(false);
        assert!(!h.is_null());
        let g = lz_generation(h);
        call(h, lz_op, "add_pages", "null");
        assert!(lz_generation(h) > g);
        let state = call(h, lz_query, "state", "null");
        assert!(state["page_count"].as_u64().unwrap() >= 8);
        assert_eq!(call(h, lz_op, "nonsense", "{}")["error"], "unknown op");
        let mut img = LzImage::empty();
        assert!(lz_render_canvas(h, 30, &raw mut img));
        assert_eq!(img.bytes_per_channel, 2);
        assert_eq!(img.len, img.width as usize * img.height as usize * 8);
        lz_image_free(&raw mut img);
        assert!(img.data.is_null());
        assert!(lz_spread_thumbnail(h, 0, 100, &raw mut img));
        lz_image_free(&raw mut img);
        lz_destroy(h);
        // Null handles are ignored.
        assert_eq!(lz_generation(std::ptr::null_mut()), 0);
        assert!(!lz_render_canvas(std::ptr::null_mut(), 30, &raw mut img));
    }

    #[test]
    fn translations_include_lumazine_texts() {
        let h = lz_create(false);
        let en = CString::new("Print sheets").unwrap();
        let out = lz_tr(en.as_ptr());
        assert!(!c_str(out).unwrap_or("").is_empty());
        lz_string_free(out);
        lz_destroy(h);
    }
}
