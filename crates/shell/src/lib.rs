//! Toolkit-independent model of LumaZine's native shell (the KDE/Qt app `lumazine-kde`).
//!
//! The egui shell and the KDE shell draw different widgets but behave the same. Everything
//! that is not drawing lives here: the [`controller`] with the session, view state and files,
//! pointer interaction on the spread ([`canvas`]), editing text on the page ([`text`]), JSON
//! view models ([`vm`]), named operations ([`ops`]), preview and thumbnail pixels
//! ([`images`]) and the settings shared with the egui shell ([`settings`]).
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

pub mod canvas;
pub mod controller;
pub mod images;
pub mod ops;
pub mod settings;
pub mod text;
pub mod vm;

pub use controller::Controller;
pub use lumazine_doc::{AssetId, SlotId};
