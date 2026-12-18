//! Toolkit-free desktop application shell with M2 math editor and M3
//! incremental evaluation for Mathcrab.
//!
//! The crate is split into pure, toolkit-independent modules — document and
//! evaluation bridge ([`domain`]), static dependency analysis ([`dependency`]),
//! incremental recalculation ([`recalc`]), debounced generation-tagged job
//! scheduling ([`scheduler`]), deterministic layout mapping
//! ([`render_bridge`], [`layout_map`]), editing primitives ([`editor`],
//! [`history`], [`session`]), preferences ([`prefs`]) and view state
//! ([`view_model`]) — plus a thin egui/eframe adapter ([`app`]). Only
//! [`app`] imports the GUI toolkit, so all editing, parsing, evaluation and
//! geometry logic can be tested headlessly without a display or GPU.

pub mod app;
pub mod dependency;
pub mod domain;
pub mod editor;
pub mod history;
pub mod layout_map;
pub mod prefs;
pub mod recalc;
pub mod render_bridge;
pub mod scheduler;
pub mod session;
pub mod startup;
pub mod view_model;
