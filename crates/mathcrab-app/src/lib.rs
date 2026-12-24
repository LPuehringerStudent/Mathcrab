//! Toolkit-free desktop application shell with worksheet authoring, file
//! lifecycle and undo integration for Mathcrab.
//!
//! The crate is split into pure, toolkit-independent modules — document and
//! evaluation bridge ([`domain`]), static dependency analysis ([`dependency`]),
//! incremental recalculation ([`recalc`]), debounced generation-tagged job
//! scheduling ([`scheduler`]), deterministic layout mapping
//! ([`render_bridge`], [`layout_map`]), editing primitives ([`editor`],
//! [`history`], [`session`]), text wrapping/caret geometry ([`text_layout`]),
//! authoring mutations ([`worksheet_authoring`]), unified undo history
//! ([`document_history`]), document colours shared by the canvas and the
//! exporter ([`document_colors`]), crash-safe save/autosave/recovery files
//! ([`document_io`]), vector PDF export ([`export`]), pure page-setup
//! geometry/conversions ([`page_setup`]), isolated OS open/print hooks
//! ([`platform`]), preferences ([`prefs`]), branding art ([`branding`]), the
//! UI icon set and its rasteriser ([`icons`]) and view state
//! ([`view_model`]) — plus a thin egui/eframe adapter ([`app`]). Only
//! [`app`] imports the GUI toolkit, so all editing, parsing, evaluation,
//! authoring, file, export and geometry logic can be tested headlessly without
//! a display or GPU.

pub mod app;
pub mod branding;
pub mod calculation;
pub mod context_menu;
pub mod control_layout;
pub mod control_settings;
pub mod controls;
pub mod dependency;
pub mod display_cache;
pub mod document_colors;
pub mod document_history;
pub mod document_io;
pub mod document_regions;
pub mod domain;
pub mod editor;
pub mod error_tracing;
pub mod export;
pub mod find_replace;
pub mod formatting;
pub mod functions_browser;
pub mod greek;
pub mod header_footer_editor;
pub mod history;
pub mod icons;
pub mod include_sheets;
pub mod layout_map;
pub mod math_look;
pub mod math_palette;
pub mod number_entry;
pub mod page_grid;
pub mod page_presentation;
pub mod page_setup;
mod pdf_fonts;
pub mod platform;
pub mod plot_fields;
pub mod plot_ui;
pub mod prefs;
pub mod recalc;
pub mod redefinition;
pub mod region_arrange;
pub mod render_bridge;
pub mod ribbon_model;
pub mod rich_text_editor;
pub mod scheduler;
pub mod session;
pub mod solve_block_ui;
pub mod spelling;
pub mod startup;
pub mod struct_editor;
pub mod symbolic_bridge;
pub mod system_fonts;
pub mod templates;
pub mod text_layout;
pub mod view_model;
pub mod worksheet_authoring;
pub mod workspace_tabs;
pub mod writing_area;
