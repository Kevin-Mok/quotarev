//! RED-first test for card `width`: `dwidth` and `pad` must match the Python
//! helpers in `dot_local/bin/executable_ai-pace` for every code point in the
//! committed golden table.

use ai_pace_rust::width::{dwidth, pad};

/// One byte per code point for 0..0x30000; generated from Python's `char_width`.
const TABLE: &[u8] = include_bytes!("golden/width_table.bin");
const LIMIT: usize = 0x30000;
const SURROGATES: usize = 0x800;

#[test]
fn every_code_point_matches_the_golden_table() {
    assert_eq!(TABLE.len(), LIMIT);
    let mut checked = 0usize;
    for cp in 0..LIMIT {
        if (0xD800..=0xDFFF).contains(&cp) {
            // Rust has no `char` for a surrogate; the table marks them 255.
            assert_eq!(TABLE[cp], 255, "U+{cp:04X} surrogate sentinel");
            continue;
        }
        let ch = char::from_u32(cp as u32).expect("non-surrogate is a char");
        let expected = if TABLE[cp] == 255 {
            1
        } else {
            TABLE[cp] as usize
        };
        assert_eq!(dwidth(&ch.to_string()), expected, "U+{cp:04X} width");
        checked += 1;
    }
    assert_eq!(checked, LIMIT - SURROGATES);
}

#[test]
fn variation_selector_pairs_are_two_wide() {
    // Base below U+1F000 plus U+FE0F counts 2 even though each char is narrower.
    assert_eq!(dwidth("\u{263A}\u{FE0F}"), 2);
    assert_eq!(dwidth("\u{2708}\u{FE0F}"), 2);
    // A base that is already wide keeps its width; the selector adds nothing.
    assert_eq!(dwidth("\u{1F600}\u{FE0F}"), 2);
    // A lone selector is zero width.
    assert_eq!(dwidth("\u{FE0F}"), 0);
}

#[test]
fn combining_marks_and_joiners_are_zero_width() {
    assert_eq!(dwidth("e\u{0301}"), 1);
    assert_eq!(dwidth("\u{200D}"), 0);
    assert_eq!(dwidth("a\u{200D}b"), 2);
    assert_eq!(dwidth("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"), 6);
}

#[test]
fn code_points_past_the_table_are_two_wide() {
    // Python's `ord(ch) >= 0x1F000` fallback covers everything past the table.
    assert_eq!(dwidth("\u{30000}"), 2);
    assert_eq!(dwidth("\u{10FFFF}"), 2);
}

#[test]
fn pad_matches_python() {
    assert_eq!(pad("abc", 5, false), "abc  ");
    assert_eq!(pad("abc", 5, true), "  abc");
    assert_eq!(pad("abc", 3, false), "abc");
    assert_eq!(pad("toolong", 3, false), "toolong");
    assert_eq!(pad("", 0, false), "");
    assert_eq!(pad("", 2, true), "  ");
    // Two wide chars measure 4 cells, so six cells leave a two-space gap.
    assert_eq!(pad("\u{65E5}\u{672C}", 6, false), "\u{65E5}\u{672C}  ");
    assert_eq!(pad("\u{1F600}", 4, true), "  \u{1F600}");
}
