//! Toolkit-free desktop application shell for Mathcrab.
//!
//! The crate is split into a pure document/evaluation/rendering bridge
//! ([`domain`], [`render_bridge`], [`view_model`]) and thin egui/eframe
//! adapters ([`app`]). Only [`app`] imports the GUI toolkit; the rest can be
//! unit-tested headlessly without a display or GPU.

pub mod app;
pub mod domain;
pub mod prefs;
pub mod render_bridge;
pub mod startup;
pub mod view_model;
