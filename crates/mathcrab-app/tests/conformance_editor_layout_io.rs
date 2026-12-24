//! TP-10 conformance test suite for `mathcrab-app` pure editor, history,
//! session, authoring, layout mapping, text layout, render bridge, view model,
//! page setup, preferences and crash-safe document I/O modules.
//!
//! Covers contracts in `docs/specs/app.md` and RFC 0003 without duplicating
//! existing unit tests or requiring a display, GPU, network, wall clock or
//! real user files.

use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use mathcrab_app::document_history::{
    DocumentHistory, DocumentSnapshot, HistoryEntry, StructuralTransaction,
};
use mathcrab_app::document_io::{
    AUTOSAVE_INTERVAL_MS, MAX_RECOVERY_SCAN_ENTRIES, MAX_RECOVERY_SNAPSHOTS, MCRAB_EXTENSION,
    RECOVERY_DIR_NAME, RecoverySnapshot, SaveError, autosave_dir_for_preferences,
    list_recovery_snapshots, recovery_paths, remove_all_recovery, remove_recovery_for,
    remove_recovery_snapshot, save_worksheet_atomic, snapshot_key, write_bytes_atomic,
    write_recovery_snapshot_at,
};
use mathcrab_app::domain::{MathLayout, PAGE_GAP, REGION_PADDING, Size as DisplaySize};
use mathcrab_app::editor::{
    EditBuffer, Selection, Template, grapheme_boundaries, next_grapheme_boundary,
    prev_grapheme_boundary, snap_grapheme_boundary,
};
use mathcrab_app::history::{
    COALESCE_WINDOW_MS, EditHistory, EditKind, EditTransaction, MAX_HISTORY_BYTES,
    MAX_HISTORY_ENTRIES,
};
use mathcrab_app::layout_map::{
    CaretGeometry, DETERMINISTIC_ADVANCE_EM, DETERMINISTIC_ASCENT_EM, DETERMINISTIC_DESCENT_EM,
    LayoutSpan, MathGeometry, deterministic_metrics_match,
};
use mathcrab_app::page_setup::{
    A4_HEIGHT_PT, A4_WIDTH_PT, DEFAULT_MARGIN_PT, LETTER_HEIGHT_PT, LETTER_WIDTH_PT, MAX_MARGIN_PT,
    MIN_CONTENT_HEIGHT_PT, MIN_CONTENT_WIDTH_PT, Margins, PAGE_DIMENSION_EPSILON_PT,
    PageOrientation, PageSetup, PageSize,
};
use mathcrab_app::prefs::{
    MAX_RECENT_FILES, PREFERENCES_FILE, Preferences, ThemePreference, load_preferences,
    parse_preferences, save_preferences, serialize_preferences,
};
use mathcrab_app::recalc::IncrementalEngine;
use mathcrab_app::render_bridge::{
    DrawOp, MAX_DRAW_DEPTH, MAX_DRAW_OPS, MAX_MATRIX_DIM, Point, Rect, layout_to_draw_ops,
    math_layout_to_draw_ops, text_width_estimate,
};
use mathcrab_app::session::{
    EditorContentSnapshot, EditorSession, ParseDiagnostic, ParseState, SourceEvent,
    linear_source_for_statement, materialize_worksheet_for_save, parse_source,
};
use mathcrab_app::text_layout::{TEXT_ADVANCE_EM, TextGeometry, wrap_text};
use mathcrab_app::view_model::{
    DEFAULT_PAN, DEFAULT_ZOOM, EvalStateSummary, MAX_ZOOM, MIN_ZOOM, ViewState, ViewportModel,
    WorksheetView,
};
use mathcrab_app::worksheet_authoring::{
    DUPLICATE_OFFSET_PT, MIN_CONTENT_HEIGHT, MIN_CONTENT_WIDTH, MOVE_STEP_PT, PAGE_STACK_GAP,
    RESIZE_STEP_PT, RegionTool, add_page, add_page_with_geometry, clamp_position_to_page,
    create_region_at, delete_region, duplicate_region, move_region_by_paged,
    move_region_to_doc_point, nearest_page_for_doc_y, page_at_doc_point, remove_page,
    resize_region_by,
};
use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement};
use mathcrab_document::{
    MAX_PAGE_DIMENSION_PT, Page, Position, RegionKind, Size, Worksheet, read_mcrab_path,
};
use mathcrab_render::{
    Baseline, DeterministicShaper, Fraction, Height, LayoutBox, LayoutStyle, Matrix, Metrics,
    Radical, Row, Subscript, Superscript, Text, TextShaper, TextStyle, Width, layout,
    layout_matrix,
};

static NEXT_TEMP_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mathcrab-tp10-{}-{label}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create isolated test tempdir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

fn make_tx(
    region_id: u64,
    kind: EditKind,
    before: &str,
    after: &str,
    selection_before: Selection,
    selection_after: Selection,
    timestamp_ms: u64,
) -> EditTransaction {
    EditTransaction {
        region_id,
        kind,
        label: "op".to_string(),
        timestamp_ms,
        before_source: before.to_string(),
        after_source: after.to_string(),
        selection_before,
        selection_after,
    }
}

fn sample_valid_worksheet() -> Worksheet {
    let mut ws = Worksheet::new("TP-10 Conformance");
    ws.add(
        Position { x: 40.0, y: 40.0 },
        RegionKind::Math(Statement::Define {
            name: "a".to_string(),
            expr: Expr::Number(6.0),
        }),
    );
    ws.add(
        Position { x: 40.0, y: 90.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("a".to_string())),
            rhs: Box::new(Expr::Number(7.0)),
        })),
    );
    ws.add(
        Position { x: 40.0, y: 140.0 },
        RegionKind::Text("Notes\nLine 2".to_string()),
    );
    ws
}

// ============================================================================
// 1. Editor (`editor.rs`)
// ============================================================================

#[test]
fn editor_grapheme_boundaries_empty_zwj_modifiers_hangul_jamo_and_snap_ties() {
    assert_eq!(grapheme_boundaries(""), vec![0]);
    assert_eq!(snap_grapheme_boundary("", 0), 0);
    assert_eq!(snap_grapheme_boundary("", 5), 0);
    assert_eq!(next_grapheme_boundary("", 0), 0);
    assert_eq!(prev_grapheme_boundary("", 0), 0);

    // Emoji skin-tone modifier and variation selector stay attached to base.
    let skin = "👍\u{1F3FD}x";
    assert_eq!(grapheme_boundaries(skin), vec![0, 8, 9]);
    let heart = "\u{2764}\u{FE0F}y";
    assert_eq!(grapheme_boundaries(heart), vec![0, 6, 7]);

    // Trailing ZWJ at EOF must not panic or underflow.
    let trailing_zwj = "a\u{200D}";
    assert_eq!(
        grapheme_boundaries(trailing_zwj),
        vec![0, trailing_zwj.len()]
    );

    // Three regional indicators group as one pair + one single.
    let three_ri = "\u{1F1E6}\u{1F1F9}\u{1F1FA}";
    assert_eq!(grapheme_boundaries(three_ri), vec![0, 8, 12]);

    // Decomposed Hangul jamo L+V+T and LV+T form single clusters.
    let jamo_lvt = "\u{1100}\u{1161}\u{11A8}z";
    assert_eq!(grapheme_boundaries(jamo_lvt), vec![0, 9, 10]);
    let lv_plus_t = "\u{AC00}\u{11A8}w";
    assert_eq!(grapheme_boundaries(lv_plus_t), vec![0, 6, 7]);

    // Midpoint ties snap to the lower boundary.
    let alpha = "α";
    assert_eq!(alpha.len(), 2);
    assert_eq!(snap_grapheme_boundary(alpha, 1), 0);
    let crab = "🦀";
    assert_eq!(crab.len(), 4);
    assert_eq!(snap_grapheme_boundary(crab, 1), 0);
    assert_eq!(snap_grapheme_boundary(crab, 2), 0);
    assert_eq!(snap_grapheme_boundary(crab, 3), 4);
}

#[test]
fn editor_grapheme_navigation_never_splits_utf8_across_all_byte_offsets() {
    let text = "a\r\ne\u{0301}👍\u{1F3FD}👨‍👩‍👧‍👦🇦🇹\u{1100}\u{1161}\u{11A8}λ";
    let boundaries = grapheme_boundaries(text);
    assert_eq!(*boundaries.first().unwrap(), 0);
    assert_eq!(*boundaries.last().unwrap(), text.len());
    for pair in boundaries.windows(2) {
        assert!(pair[0] < pair[1], "boundaries must strictly increase");
    }
    for &b in &boundaries {
        assert!(text.is_char_boundary(b));
    }
    for offset in 0..=text.len() + 4 {
        let snapped = snap_grapheme_boundary(text, offset);
        let next = next_grapheme_boundary(text, offset);
        let prev = prev_grapheme_boundary(text, offset);
        assert!(boundaries.contains(&snapped));
        assert!(boundaries.contains(&next));
        assert!(boundaries.contains(&prev));
        assert!(text.is_char_boundary(snapped));
        assert!(text.is_char_boundary(next));
        assert!(text.is_char_boundary(prev));
        if snapped < text.len() {
            assert!(next > snapped);
        } else {
            assert_eq!(next, text.len());
        }
        if snapped > 0 {
            assert!(prev < snapped);
        } else {
            assert_eq!(prev, 0);
        }
    }
}

#[test]
fn editor_reversed_selection_bounds_and_collapse_directions() {
    let sel = Selection::range(8, 2);
    assert_eq!(sel.start(), 2);
    assert_eq!(sel.end(), 8);
    assert_eq!(sel.caret_offset(), 2);
    assert_eq!(sel.byte_range(), 2..8);
    assert!(!sel.is_empty());

    let mut buf = EditBuffer::with_selection("0123456789", sel);
    assert_eq!(buf.selected_text(), Some("234567"));
    assert_eq!(buf.caret(), 2);

    // Unshifted move_right collapses to selection end; move_left collapses to start.
    assert!(buf.move_right(false));
    assert_eq!(buf.selection(), Selection::caret(8));

    assert!(buf.set_selection(8, 2));
    assert!(buf.move_left(false));
    assert_eq!(buf.selection(), Selection::caret(2));

    // Unshifted move_home / move_up collapse to start; move_end / move_down collapse to end.
    assert!(buf.set_selection(8, 2));
    assert!(buf.move_home(false));
    assert_eq!(buf.selection(), Selection::caret(2));

    assert!(buf.set_selection(8, 2));
    assert!(buf.move_end(false));
    assert_eq!(buf.selection(), Selection::caret(8));

    assert!(buf.set_selection(8, 2));
    assert!(buf.move_up(false));
    assert_eq!(buf.selection(), Selection::caret(2));

    assert!(buf.set_selection(8, 2));
    assert!(buf.move_down(false));
    assert_eq!(buf.selection(), Selection::caret(8));

    // delete_forward on non-empty selection removes the selection.
    assert!(buf.set_selection(7, 3));
    assert!(buf.delete_forward());
    assert_eq!(buf.text(), "012789");
    assert_eq!(buf.selection(), Selection::caret(3));
}

#[test]
fn editor_multiline_shift_navigation_and_unicode_column_clamping() {
    let text = "αβγδε\nxy\n123456";
    let mut buf = EditBuffer::from_source(text);
    // Start at end of first line ("αβγδε" = 10 bytes).
    let line0_end = "αβγδε".len();
    assert!(buf.set_caret(line0_end));

    // Moving down clamps column 5 to shorter line "xy" (end at byte 13).
    assert!(buf.move_down(true));
    assert_eq!(buf.selection().anchor, line0_end);
    assert_eq!(buf.caret(), "αβγδε\nxy".len());
    assert_eq!(buf.selected_text(), Some("\nxy"));

    // Moving down again preserves column 2 onto "123456".
    assert!(buf.move_down(true));
    assert_eq!(buf.caret(), "αβγδε\nxy\n12".len());

    // Moving down from last line extends to EOF.
    assert!(buf.move_down(true));
    assert_eq!(buf.caret(), text.len());

    // Moving up from first line moves to 0.
    assert!(buf.set_caret("αβ".len()));
    assert!(buf.move_up(true));
    assert_eq!(buf.selection(), Selection::range("αβ".len(), 0));

    // Document start/end with extend preserve anchor.
    assert!(buf.set_caret("αβ".len()));
    assert!(buf.move_document_end(true));
    assert_eq!(buf.selection(), Selection::range("αβ".len(), text.len()));
    assert!(buf.move_document_start(true));
    assert_eq!(buf.selection(), Selection::range("αβ".len(), 0));
}

#[test]
fn editor_buffer_constructors_restore_replace_range_and_no_op_deletes() {
    let mut buf = EditBuffer::new();
    assert_eq!(buf.text(), "");
    assert_eq!(buf.selection(), Selection::caret(0));
    assert!(!buf.delete_backward());
    assert!(!buf.delete_forward());
    assert!(!buf.delete_selection());
    assert_eq!(buf.cut_selection(), None);

    // insert_char with multi-byte Unicode and insert_newline.
    assert!(buf.insert_char('λ'));
    assert!(buf.insert_newline());
    assert!(buf.insert_char('🦀'));
    assert_eq!(buf.text(), "λ\n🦀");

    // restore returns false on identical state and clamps out-of-bounds selection.
    let current_sel = buf.selection();
    assert!(!buf.restore("λ\n🦀", current_sel));
    assert!(buf.restore("αβ", Selection::range(1, 999)));
    assert_eq!(buf.text(), "αβ");
    assert_eq!(buf.selection(), Selection::range(0, "αβ".len()));

    // replace_range with empty range and empty string is a no-op.
    assert!(!buf.replace_range(2..2, ""));

    // replace_range with reversed range (end < start) snaps to empty range at start.
    assert!(buf.replace_range(std::ops::Range { start: 4, end: 2 }, "!"));
    assert_eq!(buf.text(), "αβ!");
    assert_eq!(buf.caret(), "αβ!".len());

    // replace_range with mid-UTF-8 byte offsets snaps safely without panic.
    let mut u = EditBuffer::from_source("αβγ");
    assert!(u.replace_range(1..3, "X"));
    assert!(u.text().is_char_boundary(u.caret()));
    assert_eq!(u.text(), "Xβγ");

    // delete_forward at EOF returns false; delete_backward at 0 returns false.
    assert!(u.set_caret(u.text().len()));
    assert!(!u.delete_forward());
    assert!(u.set_caret(0));
    assert!(!u.delete_backward());
}

#[test]
fn editor_select_word_at_non_word_graphemes_empty_and_eof() {
    let mut empty = EditBuffer::new();
    assert!(!empty.select_word_at(0));

    let mut buf = EditBuffer::from_source("a + 🙂e\u{0301} end_1");
    let plus = buf.text().find('+').unwrap();
    assert!(buf.select_word_at(plus));
    assert_eq!(buf.selected_text(), Some("+"));

    let emoji = buf.text().find('🙂').unwrap();
    assert!(buf.select_word_at(emoji + 1));
    assert_eq!(buf.selected_text(), Some("🙂"));

    // Selecting at text.len() selects the final word; repeating it is a no-op returning false.
    assert!(buf.select_word_at(buf.text().len()));
    assert_eq!(buf.selected_text(), Some("end_1"));
    assert!(!buf.select_word_at(usize::MAX));
    assert_eq!(buf.selected_text(), Some("end_1"));
    // From caret 0, usize::MAX clamps cleanly to EOF and selects the final word.
    assert!(buf.set_caret(0));
    assert!(buf.select_word_at(usize::MAX));
    assert_eq!(buf.selected_text(), Some("end_1"));
}

#[test]
fn editor_ime_surrounding_exact_grapheme_counts_and_selection_override() {
    let mut buf = EditBuffer::from_source("αe\u{0301}βγ");
    let after_e_acute = "αe\u{0301}".len();
    assert!(buf.set_caret(after_e_acute));
    assert!(!buf.delete_ime_surrounding(0, 0));

    // Delete 1 grapheme before (e + combining acute) and 1 grapheme after (β).
    assert!(buf.delete_ime_surrounding(1, 1));
    assert_eq!(buf.text(), "αγ");
    assert_eq!(buf.caret(), "α".len());

    // When a selection is active, delete_ime_surrounding deletes the selection only.
    assert!(buf.set_selection(0, "α".len()));
    assert!(buf.delete_ime_surrounding(0, 0));
    assert_eq!(buf.text(), "γ");
    assert_eq!(buf.caret(), 0);
}

#[test]
fn editor_templates_metadata_and_mid_source_insertion() {
    assert_eq!(Template::ALL.len(), 4);
    let labels: Vec<&str> = Template::ALL.iter().map(|t| t.label()).collect();
    assert_eq!(labels, vec!["Fraction", "Power", "Sqrt", "Parentheses"]);
    let numbers: Vec<u8> = Template::ALL.iter().map(|t| t.shortcut_number()).collect();
    assert_eq!(numbers, vec![1, 2, 3, 4]);

    // Insert fraction template mid-expression over a partial selection.
    let mut buf = EditBuffer::from_source("y := x + 1");
    assert!(buf.set_selection(5, 6));
    assert_eq!(buf.selected_text(), Some("x"));
    assert!(buf.insert_template(Template::Fraction));
    assert_eq!(buf.text(), "y := (x)/() + 1");
    assert_eq!(buf.caret(), "y := (x)/(".len());
    assert!(buf.insert_text("3"));
    assert_eq!(buf.text(), "y := (x)/(3) + 1");
    assert!(mathcrab_parser::parse_statement(buf.text()).is_ok());

    // Insert power template mid-expression with collapsed caret.
    let mut collapsed = EditBuffer::from_source("a + b");
    assert!(collapsed.set_caret(4));
    assert!(collapsed.insert_template(Template::Power));
    assert_eq!(collapsed.text(), "a + ()^()b");
    assert_eq!(collapsed.caret(), 5);
}

// ============================================================================
// 2. Edit History (`history.rs`)
// ============================================================================

#[test]
fn history_constants_and_exact_coalesce_window_boundaries() {
    assert_eq!(MAX_HISTORY_ENTRIES, 500);
    assert_eq!(MAX_HISTORY_BYTES, 64 * 1024 * 1024);
    assert_eq!(COALESCE_WINDOW_MS, 500);

    let mut history = EditHistory::default();
    assert!(!history.can_undo());
    assert!(!history.can_redo());
    assert!(history.last_undo().is_none());
    assert!(history.undo().is_none());
    assert!(history.redo().is_none());

    // Exact inclusive boundary (delta == COALESCE_WINDOW_MS) coalesces.
    history.record(make_tx(
        1,
        EditKind::InsertChar,
        "",
        "a",
        Selection::caret(0),
        Selection::caret(1),
        1000,
    ));
    history.record(make_tx(
        1,
        EditKind::InsertChar,
        "a",
        "ab",
        Selection::caret(1),
        Selection::caret(2),
        1000 + COALESCE_WINDOW_MS,
    ));
    assert_eq!(history.undo_len(), 1);
    assert_eq!(history.last_undo().unwrap().after_source, "ab");

    // One millisecond past the window (delta == COALESCE_WINDOW_MS + 1) does not coalesce.
    history.record(make_tx(
        1,
        EditKind::InsertChar,
        "ab",
        "abc",
        Selection::caret(2),
        Selection::caret(3),
        1000 + COALESCE_WINDOW_MS * 2 + 1,
    ));
    assert_eq!(history.undo_len(), 2);
}

#[test]
fn history_discontinuity_clock_regression_and_non_insert_kinds_break_coalescing() {
    let mut history = EditHistory::default();
    history.record(make_tx(
        1,
        EditKind::InsertChar,
        "",
        "a",
        Selection::caret(0),
        Selection::caret(1),
        500,
    ));

    // Backward timestamp must not coalesce.
    history.record(make_tx(
        1,
        EditKind::InsertChar,
        "a",
        "ab",
        Selection::caret(1),
        Selection::caret(2),
        499,
    ));
    assert_eq!(history.undo_len(), 2);

    // Selection discontinuity must not coalesce.
    history.record(make_tx(
        1,
        EditKind::InsertChar,
        "ab",
        "xab",
        Selection::caret(0),
        Selection::caret(1),
        510,
    ));
    assert_eq!(history.undo_len(), 3);

    // Source discontinuity must not coalesce.
    history.record(make_tx(
        1,
        EditKind::InsertChar,
        "different",
        "different1",
        Selection::caret(1),
        Selection::caret(2),
        520,
    ));
    assert_eq!(history.undo_len(), 4);

    // Every non-InsertChar EditKind creates a distinct transaction and blocks coalescing.
    let non_coalescing = [
        EditKind::InsertText,
        EditKind::Delete,
        EditKind::Template,
        EditKind::ImeCommit,
        EditKind::Paste,
        EditKind::Cut,
    ];
    let mut prev = "different1".to_string();
    let mut ts = 530u64;
    for kind in non_coalescing {
        let len_before = history.undo_len();
        let next = format!("{prev}z");
        history.record(make_tx(
            1,
            kind,
            &prev,
            &next,
            Selection::caret(prev.len()),
            Selection::caret(next.len()),
            ts,
        ));
        assert_eq!(history.undo_len(), len_before + 1);
        prev = next;
        ts += 5;
    }
}

#[test]
fn history_undo_redo_block_coalescing_clear_redo_and_track_bytes() {
    let mut history = EditHistory::default();
    let tx1 = make_tx(
        1,
        EditKind::InsertChar,
        "",
        "a",
        Selection::caret(0),
        Selection::caret(1),
        10,
    );
    let w1 = tx1.weight_bytes();
    history.record(tx1);
    assert_eq!(history.estimated_bytes(), w1);

    let tx2 = make_tx(
        1,
        EditKind::InsertText,
        "a",
        "abc",
        Selection::caret(1),
        Selection::caret(3),
        20,
    );
    let w2 = tx2.weight_bytes();
    history.record(tx2);
    assert_eq!(history.estimated_bytes(), w1 + w2);

    // Undo moves weight from undo stack to redo stack without losing total weight.
    assert!(history.undo().is_some());
    assert_eq!(history.undo_len(), 1);
    assert_eq!(history.redo_len(), 1);
    assert_eq!(history.estimated_bytes(), w1 + w2);

    // Recording a new InsertChar after undo clears redo and does not coalesce into tx1.
    let tx3 = make_tx(
        1,
        EditKind::InsertChar,
        "a",
        "ad",
        Selection::caret(1),
        Selection::caret(2),
        25,
    );
    let w3 = tx3.weight_bytes();
    history.record(tx3);
    assert_eq!(history.redo_len(), 0);
    assert_eq!(history.undo_len(), 2);
    assert_eq!(history.estimated_bytes(), w1 + w3);

    // Redo also blocks coalescing for the immediately following InsertChar.
    assert!(history.undo().is_some());
    assert!(history.redo().is_some());
    history.record(make_tx(
        1,
        EditKind::InsertChar,
        "ad",
        "ade",
        Selection::caret(2),
        Selection::caret(3),
        30,
    ));
    assert_eq!(history.undo_len(), 3);
}

#[test]
fn history_zero_max_entries_clamps_to_one_and_tiny_byte_budget_evicts_cleanly() {
    let mut clamped = EditHistory::new(0, usize::MAX);
    clamped.record(make_tx(
        1,
        EditKind::InsertText,
        "",
        "first",
        Selection::caret(0),
        Selection::caret(5),
        1,
    ));
    clamped.record(make_tx(
        1,
        EditKind::InsertText,
        "first",
        "second",
        Selection::caret(5),
        Selection::caret(6),
        2,
    ));
    assert_eq!(clamped.undo_len(), 1);
    assert_eq!(clamped.last_undo().unwrap().after_source, "second");

    // Byte budget smaller than any single entry evicts cleanly without underflow.
    let mut tiny = EditHistory::new(10, 1);
    tiny.record(make_tx(
        1,
        EditKind::InsertText,
        "",
        "payload",
        Selection::caret(0),
        Selection::caret(7),
        1,
    ));
    assert_eq!(tiny.undo_len(), 0);
    assert_eq!(tiny.estimated_bytes(), 0);
}

// ============================================================================
// 3. Document History (`document_history.rs`)
// ============================================================================

#[test]
fn document_history_coalesce_window_structural_barrier_and_snapshot_restoration() {
    let mut history = DocumentHistory::default();
    assert!(history.undo().is_none());
    assert!(history.redo().is_none());

    history.record_text(make_tx(
        1,
        EditKind::InsertChar,
        "",
        "x",
        Selection::caret(0),
        Selection::caret(1),
        100,
    ));
    history.record_text(make_tx(
        1,
        EditKind::InsertChar,
        "x",
        "xy",
        Selection::caret(1),
        Selection::caret(2),
        100 + COALESCE_WINDOW_MS,
    ));
    assert_eq!(history.undo_len(), 1);

    // 501 ms gap breaks coalescing.
    history.record_text(make_tx(
        1,
        EditKind::InsertChar,
        "xy",
        "xyz",
        Selection::caret(2),
        Selection::caret(3),
        100 + COALESCE_WINDOW_MS * 2 + 1,
    ));
    assert_eq!(history.undo_len(), 2);

    // Structural snapshot preserves worksheet, editor content, selection, page, and view.
    let ws_before = sample_valid_worksheet();
    let mut ws_after = ws_before.clone();
    ws_after.add_page(Page::default()).unwrap();
    let mut session = EditorSession::from_worksheet(&ws_before);
    session.open_region(&ws_before, 0);
    let snap_before = DocumentSnapshot {
        worksheet: ws_before,
        editor: session.snapshot_content(),
        selected_region: Some(0),
        current_page: 0,
        view: ViewState::new(1.25, Point { x: 10.0, y: 20.0 }),
    };
    let snap_after = DocumentSnapshot {
        worksheet: ws_after,
        editor: session.snapshot_content(),
        selected_region: Some(1),
        current_page: 1,
        view: ViewState::new(2.0, Point { x: 50.0, y: 60.0 }),
    };
    assert!(snap_before.estimated_bytes() > 0);
    let structural = StructuralTransaction {
        label: "add page".to_string(),
        before: snap_before,
        after: snap_after,
    };
    assert!(structural.weight_bytes() > 0);
    history.record_structural(structural);

    // Subsequent InsertChar in same region does not coalesce across structural entry.
    history.record_text(make_tx(
        1,
        EditKind::InsertChar,
        "xyz",
        "xyz!",
        Selection::caret(3),
        Selection::caret(4),
        100 + COALESCE_WINDOW_MS * 2 + 2,
    ));
    assert_eq!(history.undo_len(), 4);

    let _ = history.undo().unwrap();
    let entry = history.undo().unwrap();
    let HistoryEntry::Structural(tx) = entry else {
        panic!("expected structural entry");
    };
    assert_eq!(tx.label, "add page");
    assert_eq!(tx.before.current_page, 0);
    assert_eq!(tx.after.current_page, 1);
    assert_eq!(tx.before.selected_region, Some(0));
    assert_eq!(tx.after.selected_region, Some(1));
    assert_eq!(tx.before.view.zoom(), 1.25);
    assert_eq!(tx.after.view.zoom(), 2.0);
    assert_eq!(tx.before.worksheet.pages.len(), 1);
    assert_eq!(tx.after.worksheet.pages.len(), 2);
}

#[test]
fn document_history_byte_budget_eviction_and_zero_entry_clamp() {
    let mut clamped = DocumentHistory::new(0, usize::MAX);
    clamped.record_text(make_tx(
        0,
        EditKind::Paste,
        "",
        "one",
        Selection::caret(0),
        Selection::caret(3),
        1,
    ));
    clamped.record_text(make_tx(
        0,
        EditKind::Paste,
        "one",
        "two",
        Selection::caret(3),
        Selection::caret(3),
        2,
    ));
    assert_eq!(clamped.undo_len(), 1);

    let ws = sample_valid_worksheet();
    let snap = DocumentSnapshot {
        worksheet: ws,
        editor: EditorContentSnapshot::default(),
        selected_region: None,
        current_page: 0,
        view: ViewState::default(),
    };
    let tx = StructuralTransaction {
        label: "structural".to_string(),
        before: snap.clone(),
        after: snap,
    };
    let single_weight = HistoryEntry::Structural(Box::new(tx.clone())).weight_bytes();
    let limit = single_weight + single_weight / 2;
    let mut bounded = DocumentHistory::new(100, limit);
    for _ in 0..5 {
        bounded.record_structural(tx.clone());
    }
    assert_eq!(bounded.undo_len(), 1);
    assert!(bounded.estimated_bytes() <= limit);
}

// ============================================================================
// 4. Editor Session (`session.rs`)
// ============================================================================

#[test]
fn session_linear_source_round_trips_all_statement_and_expr_families() {
    let cases = vec![
        Statement::Define {
            name: "v".to_string(),
            expr: Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(3.0)),
                rhs: Box::new(Expr::Ident("m".to_string())),
            },
        },
        Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string(), "y".to_string()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(Expr::Ident("x".to_string())),
                    rhs: Box::new(Expr::Number(2.0)),
                }),
                rhs: Box::new(Expr::Neg(Box::new(Expr::Ident("y".to_string())))),
            },
        },
        Statement::Evaluate(Expr::Bool(true)),
        Statement::Evaluate(Expr::String("hello world".to_string())),
        Statement::Evaluate(Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".to_string(),
        }),
        Statement::Evaluate(Expr::Compare {
            op: CompareOp::Le,
            lhs: Box::new(Expr::Ident("a".to_string())),
            rhs: Box::new(Expr::Number(10.0)),
        }),
        Statement::Evaluate(Expr::Logical {
            op: LogicalOp::And,
            lhs: Box::new(Expr::Bool(true)),
            rhs: Box::new(Expr::Not(Box::new(Expr::Bool(false)))),
        }),
        Statement::Evaluate(Expr::Vector(vec![
            Expr::Number(1.0),
            Expr::Number(2.0),
            Expr::Number(3.0),
        ])),
        Statement::Evaluate(Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![
                Expr::Number(1.0),
                Expr::Number(2.0),
                Expr::Number(3.0),
                Expr::Number(4.0),
            ],
        }),
        Statement::Evaluate(Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: None,
            end: Box::new(Expr::Number(10.0)),
        }),
        Statement::Evaluate(Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: Some(Box::new(Expr::Number(2.0))),
            end: Box::new(Expr::Number(10.0)),
        }),
        Statement::Evaluate(Expr::Index {
            target: Box::new(Expr::Ident("A".to_string())),
            indices: vec![Expr::Number(0.0), Expr::Number(1.0)],
        }),
    ];

    for stmt in &cases {
        let source = linear_source_for_statement(stmt);
        assert!(
            !source.contains('·'),
            "canonical linear source should replace middle dot: {source:?}"
        );
        let parsed = parse_source(&source);
        assert_eq!(
            parsed,
            ParseState::Valid(stmt.clone()),
            "round-trip failed for source {source:?}"
        );
    }
}

#[test]
fn session_parse_diagnostic_display_utf8_spans_and_state_predicates() {
    let empty = parse_source(" \t\r\n ");
    assert!(empty.is_empty());
    assert!(!empty.is_valid());
    assert!(empty.diagnostic().is_none());

    let valid = parse_source("42");
    assert!(valid.is_valid());
    assert!(!valid.is_empty());
    assert!(valid.diagnostic().is_none());

    // Multi-byte UTF-8 offending character has a valid UTF-8 byte span.
    let source = "λ + §";
    let invalid = parse_source(source);
    assert!(!invalid.is_valid());
    assert!(!invalid.is_empty());
    let diag: &ParseDiagnostic = invalid.diagnostic().expect("diagnostic expected");
    assert!(source.is_char_boundary(diag.span.start));
    assert!(source.is_char_boundary(diag.span.end));
    assert_eq!(&source[diag.span.clone()], "§");
    assert_eq!(diag.char_pos, 4);
    let formatted = diag.to_string();
    assert!(formatted.starts_with("parse error at 4: "));
    assert!(formatted.contains(&diag.message));
}

#[test]
fn session_text_region_editing_isolated_from_math_parsing() {
    let ws = sample_valid_worksheet();
    let mut session = EditorSession::from_worksheet(&ws);

    assert!(!session.open_text_region(&ws, 0));
    assert!(!session.open_text_region(&ws, 999));
    assert!(!session.open_region(&ws, 2));
    assert!(!session.open_region(&ws, 999));

    assert!(session.region_is_text(2));
    assert!(!session.region_is_text(0));
    assert_eq!(session.region_text_source(2), Some("Notes\nLine 2"));
    assert_eq!(session.region_text_source(0), None);
    assert_eq!(session.region_parse_state(2), None);
    assert_eq!(session.region_last_valid_statement(2), None);
    assert_eq!(session.region_last_valid_source(2), None);

    assert!(session.open_text_region(&ws, 2));
    assert_eq!(session.active_region(), Some(2));
    assert_eq!(
        session.events(),
        &[SourceEvent::RegionOpened { region_id: 2 }]
    );
    // Re-opening the same active region does not emit duplicate open events.
    assert!(session.open_text_region(&ws, 2));
    assert_eq!(session.events().len(), 1);
    session.drain_events();

    // Non-parseable prose is accepted cleanly in a text region.
    assert!(session.insert_newline());
    assert!(session.insert_text("!!! not math ???"));
    assert_eq!(
        session.region_text_source(2),
        Some("Notes\nLine 2\n!!! not math ???")
    );
    assert_eq!(session.region_parse_state(2), None);
    assert!(session.undo().is_some());
    assert_eq!(session.region_text_source(2), Some("Notes\nLine 2\n"));
}

#[test]
fn session_region_lifecycle_register_ensure_duplicate_remove_and_snapshot() {
    let ws = sample_valid_worksheet();
    let mut session = EditorSession::new();
    assert!(!session.is_editing());
    assert_eq!(session.close_region(), None);
    assert!(!session.insert_text("ignored"));
    assert!(!session.paste("ignored"));

    session.register_empty_math_region(10);
    assert_eq!(session.region_source(10), Some(""));
    assert_eq!(session.region_parse_state(10), Some(&ParseState::Empty));
    assert_eq!(session.region_last_valid_statement(10), None);

    session.register_text_region(11, "hello");
    assert!(session.region_is_text(11));
    assert_eq!(session.region_text_source(11), Some("hello"));

    // ensure_region_from_worksheet derives missing regions and ignores unknown ids.
    assert!(!session.ensure_region_from_worksheet(&ws, 999));
    let rev_before = session.revision();
    assert!(session.ensure_region_from_worksheet(&ws, 0));
    assert_eq!(session.revision(), rev_before + 1);
    assert_eq!(session.region_source(0), Some("a := 6"));
    // Second call is idempotent without bumping revision.
    assert!(session.ensure_region_from_worksheet(&ws, 0));
    assert_eq!(session.revision(), rev_before + 1);

    // duplicate_region_source copies live buffer and places caret at end.
    assert!(!session.duplicate_region_source(999, 20));
    assert!(session.open_region(&ws, 0));
    assert!(session.set_caret(0));
    assert!(session.duplicate_region_source(0, 20));
    assert_eq!(session.region_source(20), Some("a := 6"));
    assert_eq!(session.region_selection(20), Some(Selection::caret(6)));

    // snapshot_content and restore_content restore regions/active and clear preedit/journal.
    assert!(session.insert_text(" "));
    let snapshot = session.snapshot_content();
    assert!(snapshot.estimated_bytes() > 0);
    assert!(session.set_ime_preedit("comp"));
    assert!(session.remove_region_source(0));
    assert_eq!(session.active_region(), None);
    assert_eq!(session.ime_preedit(), "");
    assert!(!session.remove_region_source(0));

    session.restore_content(snapshot);
    assert_eq!(session.active_region(), Some(0));
    assert_eq!(session.region_source(0), Some(" a := 6"));
    assert_eq!(session.ime_preedit(), "");
    assert!(session.drain_journal().is_empty());
}

#[test]
fn session_journal_history_restore_event_queue_cap_and_no_op_edges() {
    let ws = sample_valid_worksheet();
    let mut session = EditorSession::from_worksheet(&ws);
    session.open_region(&ws, 0);
    session.drain_events();

    session.set_now_ms(100);
    assert_eq!(session.now_ms(), 100);
    assert!(!session.insert_text(""));
    assert!(!session.paste(""));
    assert!(!session.commit_ime(""));
    assert!(!session.clear_ime_preedit());
    assert!(!session.dirty());

    // Typing burst coalesces in internal history, while journal keeps every raw edit.
    assert!(session.insert_char('0'));
    session.set_now_ms(120);
    assert!(session.insert_char('0'));
    assert_eq!(session.undo_len(), 1);
    let journal = session.drain_journal();
    assert_eq!(journal.len(), 2);
    assert_eq!(journal[0].after_source, "a := 60");
    assert_eq!(journal[1].after_source, "a := 600");

    // IME preedit + delete_ime_surrounding clears preedit and edits source.
    assert!(session.set_ime_preedit("pre"));
    assert!(!session.set_ime_preedit("pre"));
    assert!(session.delete_ime_surrounding(2, 0));
    assert_eq!(session.ime_preedit(), "");
    assert_eq!(session.active_source(), Some("a := 6"));

    // mark_clean clears dirty flag; restore_region_source_for_history updates without
    // touching internal history stack.
    session.mark_clean();
    assert!(!session.dirty());
    let internal_undo = session.undo_len();
    assert!(session.restore_region_source_for_history(0, "a := 99", Selection::caret(7), true));
    assert_eq!(session.undo_len(), internal_undo);
    assert!(session.dirty());
    assert_eq!(session.region_source(0), Some("a := 99"));
    assert_eq!(session.region_last_valid_source(0), Some("a := 99"));
    assert!(!session.restore_region_source_for_history(999, "nope", Selection::caret(0), false));

    // Un-drained event queue is defensively capped at 1024 entries.
    session.drain_events();
    for step in 0..1100u64 {
        session.set_now_ms(1000 + step * 10);
        assert!(session.insert_char('1'));
        assert!(session.backspace());
    }
    assert_eq!(session.events().len(), 1024);
}

#[test]
fn session_materialize_worksheet_preserves_last_valid_empty_and_verbatim_text() {
    let mut ws = sample_valid_worksheet();
    let empty_id = ws.add(
        Position { x: 40.0, y: 200.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(0.0))),
    );
    let mut session = EditorSession::from_worksheet(&ws);
    session.register_empty_math_region(empty_id);

    // Region 0: valid edit -> new AST saved.
    session.open_region(&ws, 0);
    session.select_all();
    session.insert_text("a := 10");

    // Region 1: valid edit then broken edit -> last valid AST saved, not broken text.
    session.open_region(&ws, 1);
    session.select_all();
    session.insert_text("a + 5");
    session.select_all();
    session.insert_text("a +");
    assert!(
        session
            .region_parse_state(1)
            .unwrap()
            .diagnostic()
            .is_some()
    );

    // Region 2: text edit -> exact UTF-8 preserved including leading/trailing whitespace.
    session.open_text_region(&ws, 2);
    session.select_all();
    session.insert_text("  λ notes \n\tline 2  ");

    let before_original = ws.clone();
    let materialized = materialize_worksheet_for_save(&ws, &session);
    assert_eq!(
        ws, before_original,
        "original worksheet must not be mutated"
    );

    assert_eq!(
        materialized.region(0).unwrap().kind,
        RegionKind::Math(mathcrab_parser::parse_statement("a := 10").unwrap())
    );
    assert_eq!(
        materialized.region(1).unwrap().kind,
        RegionKind::Math(mathcrab_parser::parse_statement("a + 5").unwrap())
    );
    assert_eq!(
        materialized.region(2).unwrap().kind,
        RegionKind::Text("  λ notes \n\tline 2  ".to_string())
    );
    assert_eq!(
        materialized.region(empty_id).unwrap().kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(0.0)))
    );
}

// ============================================================================
// 5. Worksheet Authoring (`worksheet_authoring.rs`)
// ============================================================================

#[test]
fn authoring_constants_tool_labels_and_page_point_queries() {
    assert_eq!(MOVE_STEP_PT, 10.0);
    assert_eq!(RESIZE_STEP_PT, 10.0);
    assert_eq!(DUPLICATE_OFFSET_PT, 16.0);
    assert_eq!(MIN_CONTENT_WIDTH, 16.0);
    assert_eq!(MIN_CONTENT_HEIGHT, 12.0);
    assert_eq!(PAGE_STACK_GAP, PAGE_GAP);

    assert_ne!(RegionTool::Math.label(), RegionTool::Text.label());
    assert!(!RegionTool::Math.placement_hint().is_empty());
    assert!(!RegionTool::Text.placement_hint().is_empty());

    let mut ws = Worksheet::new("Pages");
    add_page(&mut ws).unwrap();
    assert_eq!(page_at_doc_point(&ws, Point { x: 10.0, y: 10.0 }), Some(0));
    assert_eq!(
        page_at_doc_point(
            &ws,
            Point {
                x: 10.0,
                y: 792.0 + PAGE_STACK_GAP / 2.0
            }
        ),
        None
    );
    assert_eq!(
        page_at_doc_point(
            &ws,
            Point {
                x: 10.0,
                y: 792.0 + PAGE_STACK_GAP + 10.0
            }
        ),
        Some(1)
    );
    assert_eq!(page_at_doc_point(&ws, Point { x: -1.0, y: 10.0 }), None);
    assert_eq!(
        page_at_doc_point(
            &ws,
            Point {
                x: f32::NAN,
                y: 10.0
            }
        ),
        None
    );

    assert_eq!(nearest_page_for_doc_y(&ws, -100.0), 0);
    assert_eq!(nearest_page_for_doc_y(&ws, 792.0 + 1.0), 0);
    assert_eq!(nearest_page_for_doc_y(&ws, 792.0 + PAGE_STACK_GAP - 1.0), 1);
    assert_eq!(nearest_page_for_doc_y(&ws, 100_000.0), 1);

    let mut empty_pages = Worksheet::new("Empty");
    empty_pages.pages.clear();
    assert_eq!(nearest_page_for_doc_y(&empty_pages, 50.0), 0);
}

#[test]
fn authoring_clamp_and_create_sanitize_non_finite_and_oversized_geometry() {
    let mut ws = Worksheet::new("Clamp");
    // Out-of-range page index returns default position.
    assert_eq!(
        clamp_position_to_page(
            &ws,
            5,
            Position { x: 50.0, y: 50.0 },
            DisplaySize {
                width: 20.0,
                height: 20.0
            }
        ),
        Position::default()
    );
    // Non-finite position and size sanitize cleanly.
    assert_eq!(
        clamp_position_to_page(
            &ws,
            0,
            Position {
                x: f32::NAN,
                y: f32::INFINITY
            },
            DisplaySize {
                width: f32::NAN,
                height: f32::NEG_INFINITY
            }
        ),
        Position { x: 0.0, y: 0.0 }
    );
    // Oversized region clamps to top-left (0, 0).
    assert_eq!(
        clamp_position_to_page(
            &ws,
            0,
            Position { x: 200.0, y: 200.0 },
            DisplaySize {
                width: 10_000.0,
                height: 10_000.0
            }
        ),
        Position { x: 0.0, y: 0.0 }
    );

    let id = create_region_at(
        &mut ws,
        RegionTool::Math,
        0,
        Position {
            x: f32::NAN,
            y: -50.0,
        },
    )
    .unwrap();
    assert_eq!(ws.region(id).unwrap().pos, Position { x: 0.0, y: 0.0 });

    let id2 = create_region_at(
        &mut ws,
        RegionTool::Text,
        0,
        Position {
            x: 5000.0,
            y: 5000.0,
        },
    )
    .unwrap();
    assert_eq!(
        ws.region(id2).unwrap().pos,
        Position {
            x: LETTER_WIDTH_PT,
            y: LETTER_HEIGHT_PT
        }
    );
}

#[test]
fn authoring_duplicate_delete_and_move_handle_missing_ids_and_non_finite_inputs() {
    let mut ws = Worksheet::new("Missing");
    let page_one = add_page(&mut ws).unwrap();
    let id = create_region_at(
        &mut ws,
        RegionTool::Text,
        page_one,
        Position { x: 10.0, y: 10.0 },
    )
    .unwrap();
    assert!(duplicate_region(&mut ws, 999).is_none());
    assert!(delete_region(&mut ws, 999).is_none());

    // Duplicating a region on page > 0 preserves its page assignment.
    let copy = duplicate_region(&mut ws, id).unwrap();
    assert_eq!(ws.region_page(copy), Some(page_one));
    assert_eq!(
        ws.region(copy).unwrap().pos,
        Position {
            x: 10.0 + DUPLICATE_OFFSET_PT,
            y: 10.0 + DUPLICATE_OFFSET_PT
        }
    );

    let bounds = DisplaySize {
        width: 40.0,
        height: 20.0,
    };
    assert!(!move_region_to_doc_point(
        &mut ws,
        999,
        Point { x: 10.0, y: 10.0 },
        bounds
    ));
    assert!(!move_region_to_doc_point(
        &mut ws,
        id,
        Point {
            x: f32::NAN,
            y: 10.0
        },
        bounds
    ));
    assert!(!move_region_by_paged(&mut ws, 999, 5.0, 5.0, bounds));
    assert!(!move_region_by_paged(
        &mut ws,
        id,
        f32::INFINITY,
        0.0,
        bounds
    ));
    assert!(!move_region_by_paged(&mut ws, id, 0.0, 0.0, bounds));
}

#[test]
fn authoring_heterogeneous_pages_cross_page_moves_and_middle_page_removal() {
    let mut ws = Worksheet::new("Hetero");
    let a4_landscape = Page {
        width: A4_HEIGHT_PT,
        height: A4_WIDTH_PT,
    };
    let page1 = add_page_with_geometry(&mut ws, a4_landscape).unwrap();
    let page2 = add_page(&mut ws).unwrap();
    assert_eq!((page1, page2), (1, 2));

    // Place a region near the right edge of wide page 1 and move up to narrower page 0.
    let id = create_region_at(
        &mut ws,
        RegionTool::Text,
        page1,
        Position { x: 750.0, y: 2.0 },
    )
    .unwrap();
    let bounds = DisplaySize {
        width: 80.0,
        height: 30.0,
    };
    assert!(move_region_by_paged(&mut ws, id, 0.0, -10.0, bounds));
    assert_eq!(ws.region_page(id), Some(0));
    assert_eq!(
        ws.region(id).unwrap().pos,
        Position {
            x: LETTER_WIDTH_PT - 80.0,
            y: LETTER_HEIGHT_PT - 30.0
        }
    );

    // Region on page 2 shifts cleanly to page 1 when middle page 1 is removed.
    let on_p2 = create_region_at(
        &mut ws,
        RegionTool::Math,
        page2,
        Position { x: 20.0, y: 20.0 },
    )
    .unwrap();
    assert!(!remove_page(&mut ws, 99));
    assert!(remove_page(&mut ws, page1));
    assert_eq!(ws.pages.len(), 2);
    assert_eq!(ws.region_page(on_p2), Some(1));
    assert_eq!(ws.region_page(id), Some(0));
}

#[test]
fn authoring_resize_seeding_minimum_clamp_and_noop_detection() {
    let mut ws = Worksheet::new("Resize");
    let id = create_region_at(&mut ws, RegionTool::Text, 0, Position { x: 20.0, y: 20.0 }).unwrap();
    let current = DisplaySize {
        width: 100.0,
        height: 50.0,
    };

    assert!(!resize_region_by(&mut ws, 999, current, 10.0, 10.0));
    assert!(!resize_region_by(&mut ws, id, current, f32::NAN, 10.0));
    assert!(!resize_region_by(&mut ws, id, current, 10.0, f32::INFINITY));

    // First resize seeds from current_bounds - 2 * REGION_PADDING.
    assert!(resize_region_by(&mut ws, id, current, 10.0, 5.0));
    let expected_w = (100.0 - 2.0 * REGION_PADDING).max(MIN_CONTENT_WIDTH) + 10.0;
    let expected_h = (50.0 - 2.0 * REGION_PADDING).max(MIN_CONTENT_HEIGHT) + 5.0;
    assert_eq!(
        ws.region_size(id),
        Some(Size {
            width: expected_w,
            height: expected_h
        })
    );

    // Shrinking past minimum clamps to (MIN_CONTENT_WIDTH, MIN_CONTENT_HEIGHT).
    assert!(resize_region_by(&mut ws, id, current, -5000.0, -5000.0));
    assert_eq!(
        ws.region_size(id),
        Some(Size {
            width: MIN_CONTENT_WIDTH,
            height: MIN_CONTENT_HEIGHT
        })
    );

    // Shrinking again at minimum is a no-op returning false.
    assert!(!resize_region_by(&mut ws, id, current, -10.0, -10.0));
}

#[test]
fn authoring_add_page_with_geometry_rejects_invalid_dimensions_without_mutation() {
    let mut ws = Worksheet::new("Invalid pages");
    let invalid_pages = [
        Page {
            width: 0.0,
            height: 792.0,
        },
        Page {
            width: 612.0,
            height: -1.0,
        },
        Page {
            width: f32::NAN,
            height: 792.0,
        },
        Page {
            width: f32::INFINITY,
            height: 792.0,
        },
        Page {
            width: MAX_PAGE_DIMENSION_PT + 1.0,
            height: 792.0,
        },
    ];
    for page in invalid_pages {
        assert_eq!(add_page_with_geometry(&mut ws, page), None);
    }
    assert_eq!(ws.pages.len(), 1);
}

// ============================================================================
// 6. Layout Mapping (`layout_map.rs`)
// ============================================================================

#[test]
fn layout_map_constants_caret_and_span_method_boundaries() {
    assert_eq!(DETERMINISTIC_ADVANCE_EM, 0.6);
    assert_eq!(DETERMINISTIC_ASCENT_EM, 0.8);
    assert_eq!(DETERMINISTIC_DESCENT_EM, 0.2);

    let caret = CaretGeometry {
        x: 12.0,
        baseline: 20.0,
        font_size: 10.0,
    };
    assert!(approx_eq(caret.top(), 12.0, 1e-5));
    assert!(approx_eq(caret.bottom(), 22.0, 1e-5));
    let rect = caret.rect(-5.0);
    assert_eq!(rect.width, 0.0);
    assert!(approx_eq(rect.height, 10.0, 1e-5));

    let span = LayoutSpan {
        source: 2..5,
        origin: Point { x: 10.0, y: 0.0 },
        baseline: 8.0,
        font_size: 10.0,
        advance: 6.0,
        char_sources: vec![Some(2..3), Some(3..4), Some(4..5)],
        boundaries: vec![2, 3, 4, 5],
    };
    assert_eq!(span.char_count(), 3);
    assert!(approx_eq(span.width(), 18.0, 1e-5));
    // Out-of-range slot clamps to char_count.
    assert!(approx_eq(span.caret_at_slot(99).x, 28.0, 1e-5));
    assert!(approx_eq(span.caret_for_source(0).x, 10.0, 1e-5));
    assert!(approx_eq(span.caret_for_source(99).x, 28.0, 1e-5));
    // Disjoint / inverted selection ranges return None.
    assert_eq!(span.selection_rect(&(0..2)), None);
    assert_eq!(span.selection_rect(&(5..8)), None);
    assert_eq!(
        span.selection_rect(&std::ops::Range { start: 4, end: 2 }),
        None
    );
    let partial = span.selection_rect(&(0..4)).unwrap();
    assert!(approx_eq(partial.x, 10.0, 1e-5));
    assert!(approx_eq(partial.width, 12.0, 1e-5));
}

#[test]
fn layout_map_operator_normalization_and_multi_span_selection() {
    let style = LayoutStyle::new(12.0);
    let source = "a * b - c";
    let stmt = mathcrab_parser::parse_statement(source).unwrap();
    let Statement::Evaluate(expr) = stmt else {
        panic!("expected evaluate");
    };
    let math_layout = MathLayout {
        head: None,
        body: layout(&expr, &style),
    };
    let geometry = MathGeometry::from_math_layout(source, &math_layout, &style);

    // The layout emits `·` and `−`, which map back onto ASCII `*` and `-` in source.
    let star_idx = source.find('*').unwrap();
    let minus_idx = source.find('-').unwrap();
    assert!(
        geometry.spans.iter().any(|s| s.source.contains(&star_idx)),
        "multiplication operator should map onto ASCII '*'"
    );
    assert!(
        geometry.spans.iter().any(|s| s.source.contains(&minus_idx)),
        "subtraction operator should map onto ASCII '-'"
    );

    let full_rects = geometry.selection_rects(&(0..source.len()));
    assert!(full_rects.len() >= 3);
    assert!(
        geometry
            .selection_rects(&std::ops::Range { start: 5, end: 2 })
            .is_empty()
    );
    // Out-of-bounds end clamps to source_len.
    assert_eq!(
        geometry.selection_rects(&(0..source.len() + 100)),
        full_rects
    );
}

#[test]
fn layout_map_empty_non_finite_and_unmatched_stale_source_fallbacks() {
    let empty_linear = MathGeometry::from_linear_source("", 12.0);
    assert_eq!(empty_linear.source_len, 0);
    assert_eq!(empty_linear.bounds.width, 0.0);
    assert_eq!(empty_linear.caret_geometry(0).x, 0.0);
    assert_eq!(empty_linear.hit_test(Point { x: 10.0, y: 5.0 }), 0);
    assert!(empty_linear.selection_rects(&(0..10)).is_empty());

    let nan_linear = MathGeometry::from_linear_source("abc", f32::NAN);
    assert_eq!(nan_linear.font_size, 0.0);
    assert_eq!(nan_linear.hit_test(Point { x: 10.0, y: 0.0 }), 0);

    // Completely mismatched stale AST vs edited source triggers fallback span covering whole source.
    let style = LayoutStyle::new(12.0);
    let stale_layout = MathLayout {
        head: None,
        body: layout(&Expr::Number(999.0), &style),
    };
    let source = "λ + μ";
    let geom = MathGeometry::from_math_layout(source, &stale_layout, &style);
    assert_eq!(geom.spans.len(), 1);
    assert_eq!(geom.spans[0].source, 0..source.len());
    for (byte, _) in source.char_indices() {
        let caret = geom.caret_geometry(byte);
        assert!(caret.x.is_finite());
        let hit = geom.hit_test(Point {
            x: caret.x,
            y: caret.baseline,
        });
        assert!(source.is_char_boundary(hit));
    }

    // Empty source with non-empty stale layout produces empty spans and safe fallbacks.
    let empty_geom = MathGeometry::from_math_layout("", &stale_layout, &style);
    assert!(empty_geom.spans.is_empty());
    assert_eq!(empty_geom.hit_test(Point { x: 5.0, y: 5.0 }), 0);
    assert_eq!(empty_geom.caret_geometry(5).x, 0.0);
}

#[test]
fn layout_map_caret_to_hit_test_round_trip_on_linear_and_structured_unicode() {
    let linear_src = "α + β_2 / γ";
    let linear = MathGeometry::from_linear_source(linear_src, 12.0);
    for (byte, _) in linear_src.char_indices() {
        let caret = linear.caret_geometry(byte);
        let hit = linear.hit_test(Point {
            x: caret.x,
            y: (caret.top() + caret.bottom()) / 2.0,
        });
        assert_eq!(hit, byte, "linear round-trip failed at byte {byte}");
    }
    let end_caret = linear.caret_geometry(linear_src.len());
    assert_eq!(
        linear.hit_test(Point {
            x: end_caret.x,
            y: (end_caret.top() + end_caret.bottom()) / 2.0
        }),
        linear_src.len()
    );
}

#[test]
fn layout_map_deterministic_metrics_match_detects_custom_shaper_mismatch() {
    struct WideShaper;
    impl TextShaper for WideShaper {
        fn measure(&self, text: &str, font_size: f32, _style: TextStyle) -> Metrics {
            let w = text.chars().count() as f32 * font_size * 1.5;
            Metrics::new(Width(w), Height(font_size), Baseline(font_size * 0.8))
        }
    }
    assert!(deterministic_metrics_match(&DeterministicShaper::default()));
    assert!(!deterministic_metrics_match(&WideShaper));
}

// ============================================================================
// 7. Text Layout (`text_layout.rs`)
// ============================================================================

#[test]
fn text_layout_constants_wrap_trailing_newline_narrow_width_and_non_finite_inputs() {
    assert_eq!(TEXT_ADVANCE_EM, 0.55);

    // Trailing newline creates an empty trailing line.
    let trailing = wrap_text("abc\n", 200.0, 12.0);
    assert_eq!(trailing.len(), 2);
    assert_eq!(
        (trailing[0].start, trailing[0].end, trailing[0].chars),
        (0, 3, 3)
    );
    assert_eq!(
        (trailing[1].start, trailing[1].end, trailing[1].chars),
        (4, 4, 0)
    );

    // Multiple blank lines.
    let blanks = wrap_text("\n\n\n", 200.0, 12.0);
    assert_eq!(blanks.len(), 4);

    // Non-finite, zero, or negative max_width disables soft wrap.
    for bad_width in [0.0, -50.0, f32::NAN, f32::INFINITY] {
        let lines = wrap_text("very long unbroken sentence here", bad_width, 12.0);
        assert_eq!(lines.len(), 1);
    }

    // Non-finite / zero / negative font_size produces 0 advance and no panic.
    for bad_font in [0.0, -10.0, f32::NAN, f32::INFINITY] {
        let lines = wrap_text("abcdef", 10.0, bad_font);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].width, 0.0);
    }

    // Extremely narrow max_width (smaller than 1 char) places 1 char per line without looping.
    let narrow = wrap_text("abcd", 0.1, 12.0);
    assert_eq!(narrow.len(), 4);
    for (idx, line) in narrow.iter().enumerate() {
        assert_eq!(line.chars, 1);
        assert_eq!(line.start, idx);
        assert_eq!(line.end, idx + 1);
    }
}

#[test]
fn text_layout_unicode_wrapping_covers_all_non_newline_bytes_on_char_boundaries() {
    let text = "αβγδεζηθ\n🦀🚀✨🎉";
    let lines = wrap_text(text, 20.0, 12.0);
    assert!(lines.len() >= 3);
    let mut reconstructed = String::new();
    for line in &lines {
        assert!(text.is_char_boundary(line.start));
        assert!(text.is_char_boundary(line.end));
        assert!(line.start <= line.end);
        let slice = &text[line.start..line.end];
        assert_eq!(slice.chars().count(), line.chars);
        reconstructed.push_str(slice);
    }
    let expected: String = text.chars().filter(|&c| c != '\n').collect();
    assert_eq!(reconstructed, expected);
}

#[test]
fn text_layout_geometry_clamping_multiline_selection_and_caret_hit_test_round_trip() {
    // Non-finite / negative arguments clamp to >= 1.0.
    let sanitized = TextGeometry::new("hi", f32::NAN, -5.0, 0.0);
    assert_eq!(sanitized.max_width, 1.0);
    assert_eq!(sanitized.font_size, 1.0);
    assert_eq!(sanitized.line_height, 1.0);
    assert!(sanitized.height() >= 1.0);

    let text = "αβγ\n\nδεζηθ";
    let geom = TextGeometry::new(text, 30.0, 12.0, 16.0);
    assert_eq!(geom.height(), geom.line_count() as f32 * 16.0);
    assert_eq!(geom.line_top(2), 32.0);

    // caret_x matches caret_rect.x; out-of-bounds offset clamps cleanly.
    for (byte, _) in text.char_indices() {
        let rect = geom.caret_rect(text, byte);
        assert_eq!(geom.caret_x(text, byte), rect.x);
        assert!(rect.y.is_finite() && rect.height > 0.0);
    }
    assert_eq!(
        geom.caret_x(text, usize::MAX),
        geom.caret_x(text, text.len())
    );

    // Negative / out-of-bounds hit_test points clamp safely to line 0 / last line.
    assert_eq!(geom.hit_test(text, Point { x: -50.0, y: -50.0 }), 0);
    assert_eq!(
        geom.hit_test(
            text,
            Point {
                x: 9999.0,
                y: 9999.0
            }
        ),
        text.len()
    );
    // Clicking the empty middle line (line index 1) returns its start offset.
    let empty_line_start = "αβγ\n".len();
    assert_eq!(
        geom.hit_test(text, Point { x: 10.0, y: 20.0 }),
        empty_line_start
    );

    // Caret -> hit_test round-trip on every non-newline boundary.
    let simple = "αβγ\nδεζ";
    let simple_geom = TextGeometry::new(simple, 200.0, 12.0, 16.0);
    for (byte, _) in simple.char_indices() {
        let rect = simple_geom.caret_rect(simple, byte);
        let hit = simple_geom.hit_test(
            simple,
            Point {
                x: rect.x,
                y: rect.y + rect.height / 2.0,
            },
        );
        assert_eq!(hit, byte, "text hit_test round-trip failed at byte {byte}");
    }

    // Selection across multiple wrapped + hard lines produces strictly increasing y.
    assert!(geom.selection_rects(text, &(4..4)).is_empty());
    assert!(
        geom.selection_rects(text, &std::ops::Range { start: 6, end: 2 })
            .is_empty()
    );
    let rects = geom.selection_rects(text, &(0..text.len() + 50));
    assert!(rects.len() >= 3);
    for pair in rects.windows(2) {
        assert!(pair[0].y < pair[1].y);
        assert!(pair[0].width > 0.0);
    }
}

// ============================================================================
// 8. Render Bridge (`render_bridge.rs`)
// ============================================================================

#[test]
fn render_bridge_constants_rect_sanitization_and_unicode_width_estimate() {
    assert_eq!(MAX_DRAW_DEPTH, 512);
    assert_eq!(MAX_DRAW_OPS, 200_000);
    assert_eq!(MAX_MATRIX_DIM, 4096);

    let r = Rect::new(f32::NAN, f32::INFINITY, -10.0, f32::NEG_INFINITY);
    assert_eq!(r, Rect::new(0.0, 0.0, 0.0, 0.0));

    let box_rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    assert_eq!(box_rect.right(), 40.0);
    assert_eq!(box_rect.bottom(), 60.0);
    assert!(box_rect.contains(Point { x: 10.0, y: 20.0 }));
    assert!(box_rect.contains(Point { x: 40.0, y: 60.0 }));
    assert!(!box_rect.contains(Point { x: 40.1, y: 30.0 }));
    assert!(!box_rect.contains(Point {
        x: f32::NAN,
        y: 30.0
    }));

    // text_width_estimate counts Unicode scalar values, not UTF-8 byte length.
    assert!(approx_eq(text_width_estimate("αβγ", 10.0), 18.0, 1e-5));
    assert_eq!(text_width_estimate("abc", -10.0), 0.0);
    assert_eq!(text_width_estimate("abc", f32::NAN), 0.0);
}

#[test]
fn render_bridge_text_flags_source_spans_row_alignment_and_head_omission() {
    // Empty text box emits zero ops.
    let empty_text = LayoutBox::Text(Text {
        label: None,
        text: "".into(),
        font_size: 12.0,
        style: TextStyle::NORMAL,
        metrics: Metrics::ZERO,
        muted: false,
        rotation_deg: 0.0,
        source: Some(0..0),
    });
    assert!(layout_to_draw_ops(&empty_text, Point::default()).is_empty());

    // Non-empty text preserves bold, italic, and source range.
    let styled_text = LayoutBox::Text(Text {
        label: None,
        text: "λ".into(),
        font_size: 14.0,
        style: TextStyle {
            italic: true,
            bold: true,
        },
        metrics: Metrics::new(Width(8.4), Height(14.0), Baseline(11.2)),
        muted: false,
        rotation_deg: 0.0,
        source: Some(3..5),
    });
    let ops = layout_to_draw_ops(&styled_text, Point { x: 2.0, y: 4.0 });
    assert_eq!(ops.len(), 1);
    assert_eq!(
        ops[0],
        DrawOp::TextRun {
            origin: Point { x: 2.0, y: 4.0 },
            baseline: 15.2,
            text: "λ".to_string(),
            font_size: 14.0,
            italic: true,
            bold: true,
            label: None,
            muted: false,
            rotation_deg: 0.0,
            source: Some(3..5),
        }
    );

    // Row aligns tall fraction and plain text along one shared baseline.
    let style = LayoutStyle::default();
    let expr = mathcrab_parser::parse_statement("x + 1/2").unwrap();
    let Statement::Evaluate(expr) = expr else {
        unreachable!();
    };
    let row_box = layout(&expr, &style);
    let row_ops = layout_to_draw_ops(&row_box, Point { x: 10.0, y: 20.0 });
    let x_run = row_ops
        .iter()
        .find_map(|op| match op {
            DrawOp::TextRun { text, baseline, .. } if text == "x" => Some(*baseline),
            _ => None,
        })
        .unwrap();
    let plus_run = row_ops
        .iter()
        .find_map(|op| match op {
            DrawOp::TextRun { text, baseline, .. } if text == "+" => Some(*baseline),
            _ => None,
        })
        .unwrap();
    assert!(approx_eq(x_run, plus_run, 1e-4));

    // Empty head or None head emits no head text run.
    let body = layout(&Expr::Number(5.0), &style);
    let ops_none = math_layout_to_draw_ops(
        &MathLayout {
            head: None,
            body: body.clone(),
        },
        &style,
        Point::default(),
    );
    let ops_empty_head = math_layout_to_draw_ops(
        &MathLayout {
            head: Some(String::new()),
            body,
        },
        &style,
        Point::default(),
    );
    assert_eq!(ops_none, ops_empty_head);
    assert_eq!(ops_none.len(), 1);
}

#[test]
fn render_bridge_malformed_non_finite_boxes_never_panic_and_emit_finite_ops() {
    let nan_metrics = Metrics::new(Width(f32::NAN), Height(-5.0), Baseline(f32::INFINITY));
    let leaf = LayoutBox::Text(Text {
        label: None,
        text: "a".into(),
        font_size: f32::NAN,
        style: TextStyle::NORMAL,
        metrics: nan_metrics,
        muted: false,
        rotation_deg: 0.0,
        source: None,
    });
    let boxes = vec![
        leaf.clone(),
        LayoutBox::Row(Row {
            metrics: nan_metrics,
            children: vec![leaf.clone(), leaf.clone()],
            gap: Width(f32::NEG_INFINITY),
        }),
        LayoutBox::Fraction(Fraction {
            metrics: nan_metrics,
            numerator: Box::new(leaf.clone()),
            denominator: Box::new(leaf.clone()),
            rule_thickness: Height(f32::NAN),
            gap: Height(-2.0),
            padding: Width(f32::INFINITY),
        }),
        LayoutBox::Superscript(Superscript {
            metrics: nan_metrics,
            base: Box::new(leaf.clone()),
            script: Box::new(leaf.clone()),
            shift: Height(f32::NAN),
            gap: Width(f32::NAN),
        }),
        LayoutBox::Subscript(Subscript {
            metrics: nan_metrics,
            base: Box::new(leaf.clone()),
            script: Box::new(leaf.clone()),
            shift: Height(-10.0),
            gap: Width(-2.0),
        }),
        LayoutBox::Radical(Radical {
            metrics: nan_metrics,
            radicand: Box::new(leaf.clone()),
            index: Some(Box::new(leaf.clone())),
            rule_thickness: Height(f32::NAN),
            clearance: Height(-1.0),
            gap: Width(f32::INFINITY),
            sign_width: Width(f32::NAN),
        }),
        LayoutBox::Matrix(Box::new(Matrix {
            metrics: nan_metrics,
            rows: vec![vec![], vec![]],
            column_widths: vec![],
            row_heights: vec![],
            row_baselines: vec![],
            column_gap: Width(f32::NAN),
            row_gap: Height(f32::NAN),
        })),
    ];

    for node in &boxes {
        let ops = layout_to_draw_ops(
            node,
            Point {
                x: f32::NAN,
                y: f32::INFINITY,
            },
        );
        for op in ops {
            match op {
                DrawOp::TextRun {
                    origin,
                    baseline,
                    font_size,
                    ..
                } => {
                    assert!(origin.x.is_finite() && origin.y.is_finite());
                    assert!(baseline.is_finite() && font_size.is_finite() && font_size >= 0.0);
                }
                DrawOp::Rule { rect } => {
                    assert!(rect.x.is_finite() && rect.y.is_finite());
                    assert!(rect.width.is_finite() && rect.height.is_finite());
                    assert!(rect.width >= 0.0 && rect.height >= 0.0);
                }
                DrawOp::Line { from, to, width } => {
                    assert!(from.x.is_finite() && from.y.is_finite());
                    assert!(to.x.is_finite() && to.y.is_finite());
                    assert!(width.is_finite() && width >= 0.0);
                }
                DrawOp::Polyline { points, width, .. } => {
                    assert!(width.is_finite() && width >= 0.0);
                    for p in points {
                        assert!(p.x.is_finite() && p.y.is_finite());
                    }
                }
            }
        }
    }
}

#[test]
fn render_bridge_depth_cap_op_cap_and_matrix_dim_cap_are_enforced() {
    let style = LayoutStyle::default();
    let leaf = layout(&Expr::Number(1.0), &style);

    // Build a Row chain deeper than MAX_DRAW_DEPTH + 10; leaf at bottom must be cut off.
    let mut deep = leaf.clone();
    for _ in 0..(MAX_DRAW_DEPTH + 10) {
        deep = LayoutBox::Row(Row {
            metrics: Metrics::ZERO,
            children: vec![deep],
            gap: Width(0.0),
        });
    }
    assert!(layout_to_draw_ops(&deep, Point::default()).is_empty());

    // Build a Row chain of exact depth MAX_DRAW_DEPTH: leaf at depth MAX_DRAW_DEPTH still emits.
    let mut exact = leaf.clone();
    for _ in 0..MAX_DRAW_DEPTH {
        exact = LayoutBox::Row(Row {
            metrics: Metrics::ZERO,
            children: vec![exact],
            gap: Width(0.0),
        });
    }
    assert_eq!(layout_to_draw_ops(&exact, Point::default()).len(), 1);

    // Matrix with > MAX_MATRIX_DIM columns caps emitted ops at MAX_MATRIX_DIM.
    let wide_row = vec![leaf.clone(); MAX_MATRIX_DIM + 25];
    let wide_matrix = LayoutBox::Matrix(Box::new(Matrix {
        metrics: Metrics::ZERO,
        rows: vec![wide_row],
        column_widths: vec![],
        row_heights: vec![],
        row_baselines: vec![],
        column_gap: Width(0.0),
        row_gap: Height(0.0),
    }));
    assert_eq!(
        layout_to_draw_ops(&wide_matrix, Point::default()).len(),
        MAX_MATRIX_DIM
    );

    // Op cap: 60 rows * 4000 cells = 240_000 > MAX_DRAW_OPS (200_000).
    let row_4000 = vec![leaf; 4000];
    let huge_matrix = LayoutBox::Matrix(Box::new(Matrix {
        metrics: Metrics::ZERO,
        rows: vec![row_4000; 60],
        column_widths: vec![],
        row_heights: vec![],
        row_baselines: vec![],
        column_gap: Width(0.0),
        row_gap: Height(0.0),
    }));
    assert_eq!(
        layout_to_draw_ops(&huge_matrix, Point::default()).len(),
        MAX_DRAW_OPS
    );
}

#[test]
fn render_bridge_is_deterministic_across_repeated_calls() {
    let style = LayoutStyle::default();
    let m = layout_matrix(
        &[
            vec![
                layout(&Expr::Number(1.0), &style),
                layout(&Expr::Ident("x".into()), &style),
            ],
            vec![layout(&Expr::Number(2.0), &style)],
        ],
        &style,
    );
    let ml = MathLayout {
        head: Some("M := ".to_string()),
        body: m,
    };
    let a = math_layout_to_draw_ops(&ml, &style, Point { x: 15.0, y: 25.0 });
    let b = math_layout_to_draw_ops(&ml, &style, Point { x: 15.0, y: 25.0 });
    assert_eq!(a, b);
    assert_eq!(a.len(), 4);
}

// ============================================================================
// 9. View Model (`view_model.rs`)
// ============================================================================

#[test]
fn view_model_constants_non_finite_sanitization_zoom_edges_and_reset() {
    assert_eq!(MIN_ZOOM, 0.125);
    assert_eq!(MAX_ZOOM, 8.0);
    assert_eq!(DEFAULT_ZOOM, 1.3);
    assert_eq!(DEFAULT_PAN, Point { x: 40.0, y: 40.0 });

    let mut view = ViewState::new(
        f32::INFINITY,
        Point {
            x: f32::NAN,
            y: f32::NEG_INFINITY,
        },
    );
    assert_eq!(view.zoom(), DEFAULT_ZOOM);
    assert_eq!(view.pan(), DEFAULT_PAN);

    view.set_pan(Point {
        x: f32::NAN,
        y: 12.0,
    });
    assert_eq!(view.pan(), Point { x: 0.0, y: 12.0 });

    // pan_by ignores non-finite axes while still applying finite axes.
    view.pan_by(f32::NAN, 8.0);
    assert_eq!(view.pan(), Point { x: 0.0, y: 20.0 });
    view.pan_by(5.0, f32::INFINITY);
    assert_eq!(view.pan(), Point { x: 5.0, y: 20.0 });

    // Invalid zoom_at factors are no-ops and preserve pan.
    let snapshot = view;
    for factor in [0.0, -2.0, f32::NAN, f32::INFINITY] {
        view.zoom_at(Point { x: 100.0, y: 100.0 }, factor);
        assert_eq!(view, snapshot);
    }

    // Zooming further out at MIN_ZOOM or further in at MAX_ZOOM does not drift pan.
    view.set_zoom(MIN_ZOOM);
    let at_min = view;
    view.zoom_at(Point { x: 100.0, y: 100.0 }, 0.5);
    assert_eq!(view, at_min);

    view.set_zoom(MAX_ZOOM);
    let at_max = view;
    view.zoom_at(Point { x: 100.0, y: 100.0 }, 2.0);
    assert_eq!(view, at_max);

    view.reset();
    assert_eq!(view, ViewState::default());
}

#[test]
fn view_model_doc_screen_transform_inverts_across_zoom_and_pan_grid() {
    let zooms = [MIN_ZOOM, 0.5, 1.0, 2.5, MAX_ZOOM];
    let pans = [
        Point {
            x: -120.5,
            y: -45.25,
        },
        Point { x: 0.0, y: 0.0 },
        Point { x: 340.0, y: 80.5 },
    ];
    let points = [
        Point { x: 0.0, y: 0.0 },
        Point { x: 72.0, y: 144.0 },
        Point {
            x: 612.0,
            y: 1584.0,
        },
    ];
    for zoom in zooms {
        for pan in pans {
            let view = ViewState::new(zoom, pan);
            for pt in points {
                let screen = view.doc_to_screen(pt);
                let back = view.screen_to_doc(screen);
                assert!(approx_eq(pt.x, back.x, 1e-3));
                assert!(approx_eq(pt.y, back.y, 1e-3));
            }
            let rect = Rect::new(10.0, 20.0, 50.0, 30.0);
            let srect = view.rect_to_screen(rect);
            let expected_origin = view.doc_to_screen(Point { x: 10.0, y: 20.0 });
            assert!(approx_eq(srect.x, expected_origin.x, 1e-4));
            assert!(approx_eq(srect.y, expected_origin.y, 1e-4));
            assert!(approx_eq(srect.width, 50.0 * zoom, 1e-4));
            assert!(approx_eq(srect.height, 30.0 * zoom, 1e-4));
        }
    }
}

#[test]
fn view_model_state_summary_overlapping_hit_test_page_at_and_total_bounds() {
    let mut ws = Worksheet::new("View Summary");
    ws.pages = vec![
        Page {
            width: 612.0,
            height: 792.0,
        },
        Page {
            width: 841.89,
            height: 595.276,
        },
    ];
    let id_ok = ws.add(
        Position { x: 40.0, y: 40.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(2.0))),
    );
    // Overlapping later region at the same position must win hit_test.
    let id_err = ws.add(
        Position { x: 40.0, y: 40.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Ident("missing_var".to_string()))),
    );
    let _id_text = ws.add(
        Position { x: 40.0, y: 140.0 },
        RegionKind::Text("ignored by summary".to_string()),
    );
    let id_empty = ws.add(
        Position { x: 40.0, y: 200.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(0.0))),
    );

    let mut editor = EditorSession::from_worksheet(&ws);
    editor.register_empty_math_region(id_empty);
    let sheet = WorksheetView::from_worksheet_with_editor(&ws, &editor);

    assert_eq!(
        sheet.state_summary(),
        EvalStateSummary {
            ok: 1,
            stale: 0,
            pending: 0,
            errors: 1,
            empty: 1,
        }
    );

    // Overlapping hit_test returns the topmost (later insertion order) region.
    let rect_ok = sheet.region_rect(&sheet.regions[0]);
    assert_eq!(
        sheet.hit_test(Point {
            x: rect_ok.x + 2.0,
            y: rect_ok.y + 2.0
        }),
        Some(id_err)
    );
    assert_ne!(id_ok, id_err);

    // Out-of-range page_origin returns default (0, 0).
    assert_eq!(sheet.page_origin(99), Point::default());
    // page_at hits both pages and returns None in the gap.
    assert_eq!(sheet.page_at(Point { x: 10.0, y: 10.0 }), Some(0));
    assert_eq!(
        sheet.page_at(Point {
            x: 10.0,
            y: 792.0 + PAGE_GAP / 2.0
        }),
        None
    );
    assert_eq!(
        sheet.page_at(Point {
            x: 700.0,
            y: 792.0 + PAGE_GAP + 10.0
        }),
        Some(1)
    );

    // total_bounds spans widest page and bottom of last page.
    let bounds = sheet.total_bounds();
    assert!(approx_eq(bounds.width, 841.89, 1e-2));
    assert!(approx_eq(bounds.height, 792.0 + PAGE_GAP + 595.276, 1e-2));

    // ViewportModel::region_screen_rect agrees with view.rect_to_screen.
    let mut vp = ViewportModel::new();
    vp.view.set_zoom(1.5);
    vp.view.set_pan(Point { x: 25.0, y: 35.0 });
    assert_eq!(
        vp.region_screen_rect(&sheet, &sheet.regions[0]),
        vp.view.rect_to_screen(sheet.region_rect(&sheet.regions[0]))
    );

    // Empty pages total_bounds is zero.
    let mut no_pages = Worksheet::new("None");
    no_pages.pages.clear();
    assert_eq!(
        WorksheetView::from_worksheet(&no_pages).total_bounds(),
        Rect::new(0.0, 0.0, 0.0, 0.0)
    );
}

#[test]
fn view_model_constructors_agree_across_direct_editor_and_engine_paths() {
    // Without multiplication middle-dot normalization, all three paths are strictly equal.
    let mut add_ws = Worksheet::new("Agree");
    add_ws.add(
        Position { x: 40.0, y: 40.0 },
        RegionKind::Math(Statement::Define {
            name: "a".to_string(),
            expr: Expr::Number(6.0),
        }),
    );
    add_ws.add(
        Position { x: 40.0, y: 90.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("a".to_string())),
            rhs: Box::new(Expr::Number(7.0)),
        })),
    );
    add_ws.add(
        Position { x: 40.0, y: 140.0 },
        RegionKind::Text("Notes\nLine 2".to_string()),
    );
    let add_editor = EditorSession::from_worksheet(&add_ws);
    let mut add_engine = IncrementalEngine::new();
    let add_direct = WorksheetView::from_worksheet(&add_ws);
    let add_with_editor = WorksheetView::from_worksheet_with_editor(&add_ws, &add_editor);
    let add_with_engine =
        WorksheetView::from_worksheet_with_engine(&add_ws, &add_editor, &mut add_engine);
    assert_eq!(add_direct, add_with_editor);
    assert_eq!(add_direct, add_with_engine);

    // With multiplication, editor and engine views are strictly identical and share identical
    // pages, geometry, layout, outcomes and eval states with direct evaluation (differing only
    // in `to_text` `·` vs parseable linear source `*`).
    let mul_ws = sample_valid_worksheet();
    let mul_editor = EditorSession::from_worksheet(&mul_ws);
    let mut mul_engine = IncrementalEngine::new();
    let mul_direct = WorksheetView::from_worksheet(&mul_ws);
    let mul_with_editor = WorksheetView::from_worksheet_with_editor(&mul_ws, &mul_editor);
    let mul_with_engine =
        WorksheetView::from_worksheet_with_engine(&mul_ws, &mul_editor, &mut mul_engine);
    assert_eq!(mul_with_editor, mul_with_engine);
    assert_eq!(mul_direct.pages, mul_with_editor.pages);
    assert_eq!(mul_direct.state_summary(), mul_with_editor.state_summary());
    assert_eq!(mul_direct.regions.len(), mul_with_editor.regions.len());
    for (direct_r, editor_r) in mul_direct.regions.iter().zip(&mul_with_editor.regions) {
        assert_eq!(direct_r.id, editor_r.id);
        assert_eq!(direct_r.page, editor_r.page);
        assert_eq!(direct_r.pos, editor_r.pos);
        assert_eq!(direct_r.bounds, editor_r.bounds);
        assert_eq!(direct_r.eval_state(), editor_r.eval_state());
    }
}

// ============================================================================
// 10. Page Setup (`page_setup.rs`)
// ============================================================================

#[test]
fn page_setup_constants_tokens_display_summary_and_epsilon_matching() {
    assert_eq!(LETTER_WIDTH_PT, 612.0);
    assert_eq!(LETTER_HEIGHT_PT, 792.0);
    assert_eq!(A4_WIDTH_PT, 595.276);
    assert_eq!(A4_HEIGHT_PT, 841.89);
    assert_eq!(DEFAULT_MARGIN_PT, 72.0);
    assert_eq!(MAX_MARGIN_PT, 144.0);
    assert_eq!(MIN_CONTENT_WIDTH_PT, 72.0);
    assert_eq!(MIN_CONTENT_HEIGHT_PT, 72.0);
    assert_eq!(PAGE_DIMENSION_EPSILON_PT, 0.01);

    assert_eq!(PageSize::parse("us-letter"), Some(PageSize::Letter));
    assert_eq!(PageSize::parse("  US-LETTER  "), Some(PageSize::Letter));
    assert_eq!(PageSize::parse(""), None);
    assert_eq!(PageSize::Letter.as_str(), "letter");
    assert_eq!(PageSize::Letter.label(), "Letter");
    assert_eq!(PageSize::A4.label(), "A4");

    assert_eq!(
        PageOrientation::parse(" portrait "),
        Some(PageOrientation::Portrait)
    );
    assert_eq!(PageOrientation::parse(""), None);
    assert_eq!(PageOrientation::Portrait.as_str(), "portrait");
    assert_eq!(PageOrientation::Portrait.label(), "Portrait");
    assert_eq!(PageOrientation::Landscape.label(), "Landscape");

    let setup = PageSetup {
        size: PageSize::A4,
        orientation: PageOrientation::Landscape,
        margins: Margins {
            top: 24.0,
            right: 36.0,
            bottom: 48.0,
            left: 60.0,
        },
    };
    assert_eq!(setup.to_string(), "A4 landscape");
    let summary = setup.summary();
    assert!(summary.contains("A4 landscape"));
    assert!(summary.contains("24/36/48/60"));

    // Epsilon matching within PAGE_DIMENSION_EPSILON_PT vs outside.
    assert!(setup.matches_page(&Page {
        width: A4_HEIGHT_PT + 0.005,
        height: A4_WIDTH_PT - 0.005,
    }));
    assert!(!setup.matches_page(&Page {
        width: A4_HEIGHT_PT + 0.05,
        height: A4_WIDTH_PT,
    }));
    // Swapped portrait dimensions do not match landscape setup.
    assert!(!setup.matches_page(&Page {
        width: A4_WIDTH_PT,
        height: A4_HEIGHT_PT,
    }));
}

#[test]
fn page_setup_margins_sanitized_for_scales_proportionally_and_handles_degenerate_pages() {
    // Page 100x100 leaves 28 pt horizontal/vertical margin budget (100 - 72).
    // Asymmetric margins (60, 20) preserve their 3:1 ratio when scaled down to sum to 28.
    let scaled = Margins {
        top: 60.0,
        right: 20.0,
        bottom: 20.0,
        left: 60.0,
    }
    .sanitized_for(100.0, 100.0);
    assert!(approx_eq(scaled.left + scaled.right, 28.0, 1e-4));
    assert!(approx_eq(scaled.left, 21.0, 1e-4));
    assert!(approx_eq(scaled.right, 7.0, 1e-4));
    assert!(approx_eq(scaled.top, 21.0, 1e-4));
    assert!(approx_eq(scaled.bottom, 7.0, 1e-4));

    // Page smaller than minimum content dimensions scales margins to 0.
    let tiny = Margins::uniform(36.0).sanitized_for(50.0, 50.0);
    assert_eq!(tiny, Margins::uniform(0.0));

    // Non-finite or non-positive page dimensions fall back to Letter.
    let fallback = Margins::uniform(36.0).sanitized_for(f32::NAN, -10.0);
    assert_eq!(fallback, Margins::uniform(36.0));

    // Negative infinity margin falls back to DEFAULT_MARGIN_PT.
    let neg_inf = Margins::uniform(f32::NEG_INFINITY).sanitized();
    assert_eq!(neg_inf, Margins::uniform(DEFAULT_MARGIN_PT));
}

#[test]
fn page_setup_apply_to_worksheet_pages_preserves_regions_and_handles_empty_pages() {
    let mut ws = sample_valid_worksheet();
    let page1 = ws.add_page(Page::default()).unwrap();
    assert!(ws.set_region_page(2, page1));
    assert!(ws.set_region_size(
        1,
        Some(Size {
            width: 120.0,
            height: 40.0
        })
    ));

    let setup = PageSetup {
        size: PageSize::A4,
        orientation: PageOrientation::Portrait,
        ..PageSetup::default()
    };
    setup.apply_to_worksheet_pages(&mut ws);
    assert_eq!(ws.pages.len(), 2);
    assert!(setup.matches_page(&ws.pages[0]));
    assert!(setup.matches_page(&ws.pages[1]));
    assert_eq!(ws.regions().len(), 3);
    assert_eq!(ws.region_page(2), Some(page1));
    assert_eq!(
        ws.region_size(1),
        Some(Size {
            width: 120.0,
            height: 40.0
        })
    );

    // Empty pages vector remains empty without panicking.
    ws.pages.clear();
    setup.apply_to_worksheet_pages(&mut ws);
    assert!(ws.pages.is_empty());
}

// ============================================================================
// 11. Preferences (`prefs.rs`)
// ============================================================================

#[test]
fn prefs_constants_theme_tokens_boolean_aliases_comments_and_zoom_bounds() {
    assert_eq!(PREFERENCES_FILE, "preferences.conf");
    assert_eq!(MAX_RECENT_FILES, 25);

    assert_eq!(
        ThemePreference::parse(" SYSTEM "),
        Some(ThemePreference::System)
    );
    assert_eq!(
        ThemePreference::parse("Light"),
        Some(ThemePreference::Light)
    );
    assert_eq!(ThemePreference::parse("DARK"), Some(ThemePreference::Dark));
    assert_eq!(ThemePreference::parse("sepia"), None);
    assert_eq!(ThemePreference::Light.to_string(), "light");

    // Comments, blank lines, lines without '=', and all boolean aliases.
    let text = "\
        # comment line\n\
        \n\
        no_equals_sign\n\
        theme = DARK \n\
        zoom = 0.01 \n\
        autosave = off\n\
        reduce_motion = YES\n\
        show_grid = 0\n";
    let parsed = parse_preferences(text);
    assert_eq!(parsed.theme, ThemePreference::Dark);
    assert_eq!(parsed.zoom, MIN_ZOOM);
    assert!(!parsed.autosave);
    assert!(parsed.reduce_motion);
    assert!(!parsed.show_grid);

    let on_aliases = parse_preferences("autosave=1\nreduce_motion=on\nshow_grid=yes\n");
    assert!(on_aliases.autosave);
    assert!(on_aliases.reduce_motion);
    assert!(on_aliases.show_grid);

    // Invalid boolean keeps default; non-finite zoom keeps default; negative zoom clamps to MIN_ZOOM.
    let edge = parse_preferences("autosave=maybe\nzoom=-5\n");
    assert!(edge.autosave);
    assert_eq!(edge.zoom, MIN_ZOOM);
    let inf_zoom = parse_preferences("zoom=inf\n");
    assert_eq!(inf_zoom.zoom, DEFAULT_ZOOM);
}

#[test]
fn prefs_recent_path_escaping_truncation_and_prune_missing_recent() {
    let dir = TempDir::new("prefs-recent");
    let existing_a = dir.path().join("a.mcrab");
    let existing_b = dir.path().join("b.mcrab");
    let missing = dir.path().join("gone.mcrab");
    fs::write(&existing_a, b"ok").unwrap();
    fs::write(&existing_b, b"ok").unwrap();

    let mut prefs = Preferences::default();
    prefs.add_recent(&existing_a);
    prefs.add_recent(&missing);
    prefs.add_recent(&existing_b);
    prefs.prune_missing_recent();
    assert_eq!(prefs.recent_files, vec![existing_b, existing_a]);

    // Backslash, escaped newline/carriage return, unknown escape, trailing backslash, empty recent.
    let raw = "\
        recent=C:\\\\Users\\\\demo\\\\sheet.mcrab\n\
        recent=line1\\nline2\\r\n\
        recent=keep\\xescape\\\n\
        recent=\n";
    let parsed = parse_preferences(raw);
    assert_eq!(parsed.recent_files.len(), 3);
    assert_eq!(
        parsed.recent_files[0],
        PathBuf::from("C:\\Users\\demo\\sheet.mcrab")
    );
    assert_eq!(parsed.recent_files[1], PathBuf::from("line1\nline2\r"));
    assert_eq!(parsed.recent_files[2], PathBuf::from("keep\\xescape\\"));

    // Round-trip a path containing backslashes through serialize -> parse.
    let mut win_like = Preferences::default();
    win_like.add_recent(Path::new("C:\\Work\\file.mcrab"));
    let serialized = serialize_preferences(&win_like);
    assert_eq!(parse_preferences(&serialized), win_like);

    // More than MAX_RECENT_FILES entries in input file are truncated to MAX_RECENT_FILES.
    let mut many = String::new();
    for i in 0..(MAX_RECENT_FILES + 5) {
        many.push_str(&format!("recent=/tmp/file-{i}.mcrab\n"));
    }
    assert_eq!(
        parse_preferences(&many).recent_files.len(),
        MAX_RECENT_FILES
    );
}

#[test]
fn prefs_serialize_sanitizes_invalid_values_and_corrupt_binary_falls_back() {
    let dir = TempDir::new("prefs-corrupt");
    let bad_utf8 = dir.path().join("corrupt.conf");
    fs::write(&bad_utf8, [0xFF, 0xFE, 0x00, 0x80]).unwrap();
    assert_eq!(load_preferences(&bad_utf8), Preferences::default());

    let invalid = Preferences {
        zoom: f32::NAN,
        theme: ThemePreference::Light,
        recent_files: vec![],
        autosave: true,
        page_setup: PageSetup {
            size: PageSize::Letter,
            orientation: PageOrientation::Portrait,
            margins: Margins {
                top: f32::NAN,
                right: -10.0,
                bottom: 500.0,
                left: 36.0,
            },
        },
        reduce_motion: false,
        show_grid: true,
        redefinition_warnings: Default::default(),
        default_template: None,
        language: Default::default(),
    };
    let text = serialize_preferences(&invalid);
    let parsed = parse_preferences(&text);
    assert_eq!(parsed.zoom, DEFAULT_ZOOM);
    assert_eq!(parsed.page_setup.margins.top, DEFAULT_MARGIN_PT);
    assert_eq!(parsed.page_setup.margins.right, 0.0);
    assert_eq!(parsed.page_setup.margins.bottom, MAX_MARGIN_PT);
}

#[test]
fn prefs_save_atomic_cleans_temp_on_success_and_failure() {
    let dir = TempDir::new("prefs-atomic");
    let target = dir.path().join(PREFERENCES_FILE);
    save_preferences(&target, &Preferences::default()).unwrap();
    assert!(!dir.path().join(format!("{PREFERENCES_FILE}.tmp")).exists());

    // Failure when target path is a non-empty directory cleans up `.tmp` sibling.
    let dir_target = dir.path().join("occupied_dir");
    fs::create_dir_all(&dir_target).unwrap();
    fs::write(dir_target.join("keep"), b"data").unwrap();
    assert!(save_preferences(&dir_target, &Preferences::default()).is_err());
    assert!(!dir.path().join("occupied_dir.tmp").exists());
    assert_eq!(fs::read(dir_target.join("keep")).unwrap(), b"data");
}

// ============================================================================
// 12. Document I/O (`document_io.rs`)
// ============================================================================

#[test]
fn document_io_constants_save_error_display_source_and_path_helpers() {
    assert_eq!(AUTOSAVE_INTERVAL_MS, 1500);
    assert_eq!(MAX_RECOVERY_SNAPSHOTS, 32);
    assert_eq!(MAX_RECOVERY_SCAN_ENTRIES, 1024);
    assert_eq!(MCRAB_EXTENSION, "mcrab");
    assert_eq!(RECOVERY_DIR_NAME, "recovery");

    let io_err = SaveError::from(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
    assert!(io_err.to_string().contains("I/O error"));
    assert!(io_err.source().is_some());

    let mut invalid_ws = Worksheet::new("Bad");
    invalid_ws.pages.clear();
    let dir = TempDir::new("save-err");
    let fmt_err = save_worksheet_atomic(&dir.path().join("bad.mcrab"), &invalid_ws).unwrap_err();
    assert!(matches!(fmt_err, SaveError::Format(_)));
    assert!(fmt_err.to_string().contains("invalid worksheet"));
    assert!(fmt_err.source().is_some());

    // snapshot_key & recovery_paths contracts.
    assert_eq!(snapshot_key(None), "untitled");
    let k1 = snapshot_key(Some(Path::new("/tmp/one.mcrab")));
    let k2 = snapshot_key(Some(Path::new("/tmp/two.mcrab")));
    assert_eq!(k1.len(), 16);
    assert!(k1.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(k1, k2);

    let (snap, meta) = recovery_paths(Path::new("/var/recovery"), None);
    assert_eq!(snap, PathBuf::from("/var/recovery/recovery-untitled.mcrab"));
    assert_eq!(meta, PathBuf::from("/var/recovery/recovery-untitled.meta"));

    assert_eq!(autosave_dir_for_preferences(Path::new("/")), None);
}

#[test]
fn document_io_write_bytes_atomic_replaces_existing_and_cleans_temp_on_failure() {
    let dir = TempDir::new("atomic-bytes");
    let file = dir.path().join("doc.mcrab");
    write_bytes_atomic(&file, b"version 1").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"version 1");

    write_bytes_atomic(&file, b"version 2 longer payload").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"version 2 longer payload");

    // No leftover temp siblings remain.
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty());

    // Parent path blocked by a regular file fails without corrupting the blocker.
    let blocker = dir.path().join("blocker");
    fs::write(&blocker, b"untouched").unwrap();
    assert!(write_bytes_atomic(&blocker.join("child.mcrab"), b"data").is_err());
    assert_eq!(fs::read(&blocker).unwrap(), b"untouched");

    // Target path that is a non-empty directory fails and removes its temp sibling.
    let occupied = dir.path().join("occupied");
    fs::create_dir_all(&occupied).unwrap();
    fs::write(occupied.join("inside"), b"stay").unwrap();
    assert!(write_bytes_atomic(&occupied, b"data").is_err());
    let leftovers_after_fail: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
        .collect();
    assert!(leftovers_after_fail.is_empty());
    assert_eq!(fs::read(occupied.join("inside")).unwrap(), b"stay");
}

#[test]
fn document_io_recovery_meta_escaping_overwrite_and_display_name_edge_cases() {
    let dir = TempDir::new("recovery-meta");
    let ws1 = sample_valid_worksheet();
    let mut ws2 = ws1.clone();
    ws2.title = "Updated".to_string();

    // Path with spaces, backslashes and Unicode round-trips through meta sidecar.
    let tricky_path = Path::new("dir\\sub dir\\λ_sheet.mcrab");
    let first = write_recovery_snapshot_at(dir.path(), &ws1, Some(tricky_path), 1000).unwrap();
    assert_eq!(first.original_path.as_deref(), Some(tricky_path));

    // Overwriting same document identity updates timestamp & worksheet in place.
    let second = write_recovery_snapshot_at(dir.path(), &ws2, Some(tricky_path), 2000).unwrap();
    assert_eq!(first.snapshot_path, second.snapshot_path);
    let listed = list_recovery_snapshots(dir.path());
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].timestamp_secs, 2000);
    assert_eq!(listed[0].original_path.as_deref(), Some(tricky_path));
    assert_eq!(read_mcrab_path(&listed[0].snapshot_path).unwrap(), ws2);

    // RecoverySnapshot::display_name falls back to "Untitled" when path has no file_name.
    let root_snap = RecoverySnapshot {
        snapshot_path: dir.path().join("a.mcrab"),
        metadata_path: dir.path().join("a.meta"),
        original_path: Some(PathBuf::from("/")),
        timestamp_secs: 1,
    };
    assert_eq!(root_snap.display_name(), "Untitled");
}

#[test]
fn document_io_recovery_list_ignores_all_corrupt_variants_and_sorts_deterministically() {
    let dir = TempDir::new("recovery-corrupt");
    let ws = sample_valid_worksheet();
    let valid_bytes = mathcrab_document::to_mcrab_bytes(&ws).unwrap();

    // Missing directory returns empty vec without error/panic.
    assert!(list_recovery_snapshots(&dir.path().join("does-not-exist")).is_empty());

    // 1. Missing .meta sidecar.
    fs::write(dir.path().join("recovery-nometa.mcrab"), &valid_bytes).unwrap();
    // 2. Wrong version in .meta.
    fs::write(dir.path().join("recovery-badver.mcrab"), &valid_bytes).unwrap();
    fs::write(
        dir.path().join("recovery-badver.meta"),
        b"version=2\ntimestamp=10\n",
    )
    .unwrap();
    // 3. Missing timestamp in .meta.
    fs::write(dir.path().join("recovery-nots.mcrab"), &valid_bytes).unwrap();
    fs::write(dir.path().join("recovery-nots.meta"), b"version=1\n").unwrap();
    // 4. Non-UTF-8 .meta.
    fs::write(dir.path().join("recovery-badutf8.mcrab"), &valid_bytes).unwrap();
    fs::write(dir.path().join("recovery-badutf8.meta"), [0xFF, 0xFE]).unwrap();
    // 5. Non-recovery prefix .mcrab file.
    fs::write(dir.path().join("other.mcrab"), &valid_bytes).unwrap();
    fs::write(dir.path().join("other.meta"), b"version=1\ntimestamp=99\n").unwrap();
    // 6. Unrelated extension.
    fs::write(dir.path().join("recovery-notes.txt"), b"hello").unwrap();

    // Valid snapshots with equal timestamp sort deterministically by snapshot_path ascending,
    // and newer timestamps sort first.
    let p_a = Path::new("/tmp/tie-a.mcrab");
    let p_b = Path::new("/tmp/tie-b.mcrab");
    let p_new = Path::new("/tmp/newest.mcrab");
    let snap_a = write_recovery_snapshot_at(dir.path(), &ws, Some(p_a), 500).unwrap();
    let snap_b = write_recovery_snapshot_at(dir.path(), &ws, Some(p_b), 500).unwrap();
    let snap_new = write_recovery_snapshot_at(dir.path(), &ws, Some(p_new), 900).unwrap();

    let listed = list_recovery_snapshots(dir.path());
    assert_eq!(listed.len(), 3);
    assert_eq!(listed[0].snapshot_path, snap_new.snapshot_path);
    let expected_tie = if snap_a.snapshot_path < snap_b.snapshot_path {
        [snap_a.snapshot_path, snap_b.snapshot_path]
    } else {
        [snap_b.snapshot_path, snap_a.snapshot_path]
    };
    assert_eq!(listed[1].snapshot_path, expected_tie[0]);
    assert_eq!(listed[2].snapshot_path, expected_tie[1]);
}

#[test]
fn document_io_recovery_caps_listed_snapshots_and_bounds_directory_scans() {
    let dir = TempDir::new("recovery-caps");
    let ws = sample_valid_worksheet();

    // Write MAX_RECOVERY_SNAPSHOTS + 6 distinct snapshots; only the newest 32 are returned.
    let total = MAX_RECOVERY_SNAPSHOTS + 6;
    for idx in 0..total {
        let orig = PathBuf::from(format!("/tmp/cap-sheet-{idx}.mcrab"));
        write_recovery_snapshot_at(dir.path(), &ws, Some(&orig), 10_000 + idx as u64).unwrap();
    }
    let listed = list_recovery_snapshots(dir.path());
    assert_eq!(listed.len(), MAX_RECOVERY_SNAPSHOTS);
    assert_eq!(listed[0].timestamp_secs, 10_000 + (total as u64 - 1));
    assert_eq!(
        listed.last().unwrap().timestamp_secs,
        10_000 + (total - MAX_RECOVERY_SNAPSHOTS) as u64
    );

    // Bounded scan: directory with > MAX_RECOVERY_SCAN_ENTRIES unrelated files completes cleanly.
    let noisy = TempDir::new("recovery-noisy");
    for idx in 0..(MAX_RECOVERY_SCAN_ENTRIES + 30) {
        fs::write(noisy.path().join(format!("junk-{idx}.tmp")), b"").unwrap();
    }
    assert!(list_recovery_snapshots(noisy.path()).is_empty());
}

#[test]
fn document_io_recovery_invalid_worksheet_and_idempotent_selective_removal() {
    let dir = TempDir::new("recovery-remove");
    let mut invalid = Worksheet::new("Bad");
    invalid.pages.clear();
    let err = write_recovery_snapshot_at(dir.path(), &invalid, None, 100).unwrap_err();
    assert!(matches!(err, SaveError::Format(_)));
    assert!(list_recovery_snapshots(dir.path()).is_empty());

    let ws = sample_valid_worksheet();
    let keep = dir.path().join("keep.mcrab");
    fs::write(&keep, b"user file").unwrap();
    let snap = write_recovery_snapshot_at(dir.path(), &ws, None, 100).unwrap();
    let orig = Path::new("/tmp/doc-to-clear.mcrab");
    write_recovery_snapshot_at(dir.path(), &ws, Some(orig), 200).unwrap();

    // Removing the same snapshot twice is idempotent (no NotFound error).
    remove_recovery_snapshot(&snap).unwrap();
    remove_recovery_snapshot(&snap).unwrap();
    remove_recovery_for(dir.path(), Some(orig)).unwrap();
    remove_recovery_for(dir.path(), Some(orig)).unwrap();

    // remove_all_recovery removes recovery-* files while preserving unrelated user files.
    write_recovery_snapshot_at(dir.path(), &ws, None, 300).unwrap();
    remove_all_recovery(dir.path()).unwrap();
    assert!(list_recovery_snapshots(dir.path()).is_empty());
    assert_eq!(fs::read(&keep).unwrap(), b"user file");

    // remove_all_recovery on a nonexistent directory succeeds cleanly.
    remove_all_recovery(&dir.path().join("missing-dir")).unwrap();
}
