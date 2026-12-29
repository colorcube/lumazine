//! The user settings LumaZine's shells share: `$XDG_CONFIG_HOME/lumazine/settings.json`
//! (fallback `$HOME/.config/lumazine/settings.json`). The egui shell writes more keys there
//! (theme, scale, dock places); this model reads and writes only the shared ones and keeps
//! every other key as it is.

use lumaprint_doc::CanvasBackdropTone;
use lumazine_doc::{DuplexOffset, ImageFit};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// Look of the layout grid on the spread (same names as the egui shell's `GridViewStyle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GridViewStyle {
    /// Each grid cell as a thin box.
    #[default]
    Blocks,
    /// Dashed guide lines across each page.
    DashedLines,
}

/// Length of *File → Recent projects*.
pub const RECENT_PROJECTS_MAX: usize = 10;

/// The shared settings.
#[derive(Debug, Clone, Default)]
pub struct SharedSettings {
    /// File the settings are read from and written to (`None`: kept in memory only).
    path: Option<PathBuf>,
    /// All keys of the file, the shared ones included (written back with the changes).
    raw: Map<String, Value>,
    pub default_image_fit: ImageFit,
    pub grid_view_style: GridViewStyle,
    /// *View → Workspace background* (the tones of LumaPrint).
    pub canvas_backdrop: CanvasBackdropTone,
    /// Screen calibration for the real-size zoom: physical screen pixels per millimeter.
    pub screen_pixels_per_mm: Option<f32>,
    /// Recently chosen fonts, shown first in the font list.
    pub recent_fonts: Vec<String>,
    /// Recently opened or saved projects, newest first.
    pub recent_projects: Vec<PathBuf>,
    /// Measured duplex offsets per printer and paper size.
    pub duplex_offsets: Vec<DuplexOffset>,
}

impl SharedSettings {
    /// The settings file of the user.
    #[must_use]
    pub fn default_path() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed).join("lumazine/settings.json"));
            }
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .map(|h| PathBuf::from(h).join(".config/lumazine/settings.json"))
    }

    /// Reads the settings from `path` (defaults where the file or a key is missing).
    #[must_use]
    pub fn load(path: Option<PathBuf>) -> Self {
        let raw: Map<String, Value> = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        fn get<T: serde::de::DeserializeOwned + Default>(raw: &Map<String, Value>, key: &str) -> T {
            raw.get(key)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default()
        }
        Self {
            default_image_fit: get(&raw, "default_image_fit"),
            grid_view_style: get(&raw, "grid_view_style"),
            canvas_backdrop: get(&raw, "canvas_backdrop"),
            screen_pixels_per_mm: get(&raw, "screen_pixels_per_mm"),
            recent_fonts: get(&raw, "recent_fonts"),
            recent_projects: get(&raw, "recent_projects"),
            duplex_offsets: get(&raw, "duplex_offsets"),
            raw,
            path,
        }
    }

    /// Writes the settings (nothing without a file).
    pub fn save(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let mut put = |key: &str, value: Value| {
            self.raw.insert(key.to_string(), value);
        };
        put(
            "default_image_fit",
            serde_json::to_value(self.default_image_fit).unwrap_or(Value::Null),
        );
        put(
            "grid_view_style",
            serde_json::to_value(self.grid_view_style).unwrap_or(Value::Null),
        );
        put(
            "canvas_backdrop",
            serde_json::to_value(self.canvas_backdrop).unwrap_or(Value::Null),
        );
        put(
            "screen_pixels_per_mm",
            serde_json::to_value(self.screen_pixels_per_mm).unwrap_or(Value::Null),
        );
        put(
            "recent_fonts",
            serde_json::to_value(&self.recent_fonts).unwrap_or(Value::Null),
        );
        put(
            "recent_projects",
            serde_json::to_value(&self.recent_projects).unwrap_or(Value::Null),
        );
        put(
            "duplex_offsets",
            serde_json::to_value(&self.duplex_offsets).unwrap_or(Value::Null),
        );
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.raw) {
            let _ = std::fs::write(path, json);
        }
    }

    /// Puts `path` first in the recent projects, without duplicates.
    pub fn remember_project(&mut self, path: &Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.recent_projects.retain(|p| *p != path);
        self.recent_projects.insert(0, path);
        self.recent_projects.truncate(RECENT_PROJECTS_MAX);
    }

    /// Keeps the measured duplex offset of a printer and paper size.
    pub fn set_duplex_offset(&mut self, printer: &str, paper_size: &str, offset_mm: (f64, f64)) {
        if let Some(entry) = self
            .duplex_offsets
            .iter_mut()
            .find(|o| o.printer == printer && o.paper_size == paper_size)
        {
            entry.offset_mm = offset_mm;
        } else {
            self.duplex_offsets.push(DuplexOffset {
                printer: printer.to_string(),
                paper_size: paper_size.to_string(),
                offset_mm,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_keys_survive_and_shared_ones_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"ui_theme":"dark","ui_scale":1.1,"grid_view_style":"DashedLines","recent_fonts":["Serif"]}"#,
        )
        .unwrap();
        let mut s = SharedSettings::load(Some(path.clone()));
        assert_eq!(s.grid_view_style, GridViewStyle::DashedLines);
        assert_eq!(s.recent_fonts, vec!["Serif".to_string()]);
        s.default_image_fit = ImageFit::Fill;
        s.canvas_backdrop = CanvasBackdropTone::LightGray;
        s.set_duplex_offset("P900", "A4", (0.5, -0.2));
        s.set_duplex_offset("P900", "A4", (0.4, -0.2));
        s.save();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["ui_theme"], "dark");
        assert_eq!(raw["default_image_fit"], "Fill");
        let again = SharedSettings::load(Some(path));
        assert_eq!(again.duplex_offsets.len(), 1);
        assert_eq!(again.duplex_offsets[0].offset_mm, (0.4, -0.2));
        assert_eq!(again.default_image_fit, ImageFit::Fill);
        assert_eq!(again.canvas_backdrop, CanvasBackdropTone::LightGray);
    }

    #[test]
    fn recent_projects_newest_first_without_duplicates() {
        let mut s = SharedSettings::default();
        for name in ["a", "b", "a"] {
            s.remember_project(Path::new(name));
        }
        assert_eq!(
            s.recent_projects,
            vec![PathBuf::from("a"), PathBuf::from("b")]
        );
    }
}
