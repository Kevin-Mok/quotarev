//! Display width, ported from `char_width`, `dwidth` and `pad` in
//! `dot_local/bin/executable_ai-pace`. Per-code-point widths are embedded from
//! the Python-generated golden table, so a Unicode version drift in Rust can
//! never change a rendered cell.
//! owned by card width

/// One byte per code point for 0..0x30000, generated from Python's `char_width`.
const TABLE: &[u8] = include_bytes!("../tests/golden/width_table.bin");

const VS16: char = '\u{FE0F}';

/// Width of one code point in terminal cells. `255` marks a surrogate entry
/// and is treated as one cell; code points past the table are above U+1F000,
/// where Python also returns two.
fn char_width(ch: char) -> usize {
    let raw = TABLE.get(ch as usize).copied().unwrap_or(2);
    if raw == 255 {
        1
    } else {
        raw as usize
    }
}

/// Width of `text` in terminal cells, holding Python's variation-selector rule:
/// a base below U+1F000 followed by U+FE0F counts as two cells.
pub fn dwidth(text: &str) -> usize {
    let mut total = 0;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if chars.peek() == Some(&VS16) && (ch as u32) < 0x1F000 {
            total += 2;
            chars.next();
            continue;
        }
        total += char_width(ch);
    }
    total
}

/// Left- or right-pad `text` to `width` terminal cells, never truncating it.
pub fn pad(text: &str, width: usize, right: bool) -> String {
    let gap = width.saturating_sub(dwidth(text));
    let spaces = " ".repeat(gap);
    if right {
        spaces + text
    } else {
        text.to_owned() + &spaces
    }
}
