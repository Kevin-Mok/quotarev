//! Wide dashboard table and the `render` width selector, ported from
//! `lane_pace` through `paint_background_line` in
//! `dot_local/bin/executable_ai-pace`.
//!
//! The module is a directory so no file grows past 1000 lines: `rows` holds
//! row assembly and the lane/window helpers, `text` the string and number
//! helpers, `style` the colors and heat scale. Every public path stays at
//! `crate::render::<name>`, re-exported below, so callers never move.

mod rows;
mod style;
mod text;

use crate::types::State;
use crate::width::{dwidth, pad};

use style::{
    cell_duration_hours, cell_pct, pace_cell_color, pace_color, paint, scale_style, STATUS_COLOR,
    TERMINAL_BASE, TERMINAL_RESET,
};
use text::{asc, strip_ansi};

pub use rows::{
    assemble_rows, detail_lines, lane_daily_allowance, lane_pace, lane_use_now, limiting_window,
    pace_advice, pace_text, reset_display, short_model, window_budget, window_pace_text, Row,
    RowItem, AssembledRows, fmt_sustain, free_flash_limits_summary, free_pool_line,
    free_table_pace, free_track_line, allowance_text,
};
pub use style::paint_background_line;
pub use text::abbrev_ds;

use rows::{span_of, status_text};

const FIRE: &str = "\u{1F525}";

/// Table lookup on a `&[(&str, T)]`, standing in for the Python dicts.
pub(crate) fn lookup<'a, T>(table: &'a [(&str, T)], key: &str) -> Option<&'a T> {
    table
        .iter()
        .find_map(|(name, value)| (*name == key).then_some(value))
}

/// Python `render_wide`: the aligned table with optional details and bench.
pub fn render_wide(
    state: &State,
    plain: bool,
    color: bool,
    details: bool,
    debug: bool,
    compact: bool,
) -> String {
    let icon = |glyph: &str, fallback: &str| -> String {
        if plain {
            fallback.to_owned()
        } else {
            glyph.to_owned()
        }
    };
    let box_char = if plain { "-" } else { "\u{2500}" };
    let mut out: Vec<String> = Vec::new();

    let mut alerts: Vec<&str> = Vec::new();
    for warning in &state.warnings {
        if warning.text.starts_with("THROTTLE ") {
            continue;
        }
        alerts.push(&warning.text);
    }
    if !alerts.is_empty() {
        out.push(paint(
            &format!("{} Critical", icon("\u{26a0}\u{fe0f}", "!")),
            Some("bold"),
            plain,
            color,
        ));
        for text in alerts {
            let glyph = icon("\u{26a0}\u{fe0f}", "!");
            out.push(format!(
                "  {}",
                paint(
                    &(pad(&glyph, 2, false) + " " + text),
                    Some("yellow"),
                    plain,
                    color
                )
            ));
        }
        out.push(String::new());
    }

    let heads: [&[&str]; 8] = [
        &["Lane"],
        &["Best for"],
        &["Use now"],
        &["Left"],
        &["Resets"],
        &["Pace", "tok/24h"],
        &["Burn"],
        &["Status"],
    ];
    let gap = if compact { " " } else { "  " };
    let assembled = assemble_rows(state, plain, debug);
    let all_rows = &assembled.all_rows;

    let mut cells: Vec<[Vec<String>; 8]> = Vec::new();
    for item in all_rows {
        let RowItem::Row(row) = item else {
            continue;
        };
        let advance = |line: &str| abbrev_ds(&asc(line, plain));
        cells.push([
            vec![advance(&row.name)],
            row.best.iter().map(|line| advance(line)).collect(),
            row.use_now.iter().map(|line| advance(line)).collect(),
            row.left.iter().map(|line| advance(line)).collect(),
            row.resets.iter().map(|line| advance(line)).collect(),
            row.pace.iter().map(|line| advance(line)).collect(),
            row.rate.iter().map(|line| advance(line)).collect(),
            vec![status_text(&row.status).to_owned()],
        ]);
    }

    let mut widths: Vec<usize> = Vec::with_capacity(heads.len());
    for (index, head) in heads.iter().enumerate() {
        let mut candidates: Vec<&str> = head.to_vec();
        for row in &cells {
            candidates.extend(row[index].iter().map(String::as_str));
        }
        widths.push(candidates.into_iter().map(dwidth).max().unwrap_or(0));
    }

    let value_rows: Vec<&Row> = all_rows
        .iter()
        .filter_map(|item| match item {
            RowItem::Row(row) => Some(row),
            RowItem::Divider(_) => None,
        })
        .collect();
    let (left_lo, left_hi) = span_of(
        value_rows
            .iter()
            .flat_map(|row| row.left.iter().filter_map(|line| cell_pct(line)))
            .collect(),
    );
    let (burn_lo, burn_hi) = span_of(
        value_rows
            .iter()
            .flat_map(|row| row.rate.iter().filter_map(|line| cell_pct(line)))
            .collect(),
    );
    let (reset_lo, reset_hi) = span_of(
        value_rows
            .iter()
            .flat_map(|row| {
                row.resets
                    .iter()
                    .filter_map(|line| cell_duration_hours(line))
            })
            .collect(),
    );

    let head_height = heads.iter().map(|head| head.len()).max().unwrap_or(0);
    for line_index in 0..head_height {
        let mut line = String::from("  ");
        line += &heads
            .iter()
            .enumerate()
            .map(|(index, head)| {
                pad(
                    head.get(line_index).copied().unwrap_or(""),
                    widths[index],
                    false,
                )
            })
            .collect::<Vec<String>>()
            .join(gap);
        out.push(paint(line.trim_end(), Some("dim"), plain, color));
    }
    let divider = String::from("  ")
        + &widths
            .iter()
            .map(|width| box_char.repeat(*width))
            .collect::<Vec<String>>()
            .join(gap);
    out.push(paint(&divider, Some("dim"), plain, color));

    let divider_width = widths.iter().sum::<usize>() + gap.chars().count() * (widths.len() - 1);
    let mut row_cells = cells.iter();
    for item in all_rows {
        let row = match item {
            RowItem::Row(row) => row,
            RowItem::Divider(section) => {
                let label = format!(" {} Back off {} {section} ", icon(FIRE, "!"), box_char);
                let remaining = divider_width.saturating_sub(dwidth(&label));
                let left_dash = remaining / 2;
                let right_dash = remaining - left_dash;
                out.push(
                    String::from("  ")
                        + &paint(
                            &(box_char.repeat(left_dash) + &label + &box_char.repeat(right_dash)),
                            Some("red"),
                            plain,
                            color,
                        ),
                );
                continue;
            }
        };
        let specs = row_cells.next().expect("one spec per value row");
        let left_style = if row.left_min >= 50.0 {
            "green"
        } else if row.left_min >= 20.0 {
            "yellow"
        } else {
            "red"
        };
        let status_color = lookup(&STATUS_COLOR, &row.status).copied();
        let rate_burns: &[Option<f64>] = if row.rate_burns.is_empty() {
            &[None]
        } else {
            &row.rate_burns
        };
        let row_height = specs.iter().map(Vec::len).max().unwrap_or(0);
        for line_index in 0..row_height {
            let mut line_cells: Vec<String> = Vec::new();
            for (index, cells) in specs.iter().enumerate() {
                let text = cells.get(line_index).map(String::as_str).unwrap_or("");
                let pad_len = widths[index].saturating_sub(dwidth(text));
                let padding = " ".repeat(pad_len);
                let style = if !plain && color && !text.is_empty() {
                    let burn = rate_burns.get(line_index).copied().flatten();
                    match index {
                        3 => scale_style(cell_pct(text), left_lo, left_hi, Some(left_style)),
                        4 => scale_style(cell_duration_hours(text), reset_lo, reset_hi, None),
                        5 => pace_cell_color(text, burn.or(row.pace_burn)),
                        6 => scale_style(cell_pct(text), burn_lo, burn_hi, pace_color(burn)),
                        7 => status_color.map(str::to_owned),
                        _ => None,
                    }
                } else {
                    None
                };
                match style {
                    Some(style) => {
                        line_cells.push(paint(text, Some(style.as_str()), plain, color) + &padding)
                    }
                    None => line_cells.push(text.to_owned() + &padding),
                }
            }
            out.push(
                (String::from("  ") + &line_cells.join(gap))
                    .trim_end()
                    .to_owned(),
            );
        }
    }

    if details {
        out.push(String::new());
        out.push(paint("Details", Some("bold"), plain, color));
        out.extend(detail_lines(state));
    }

    if debug {
        let painter = |text: &str, style: Option<&str>| paint(text, style, plain, color);
        let kimi_lines = crate::bench::render_kimi(state, false, plain, color, &painter);
        if !kimi_lines.is_empty() {
            out.push(String::new());
            out.extend(kimi_lines);
        }
    }

    let text = abbrev_ds(&out.join("\n"));
    if color && !plain {
        return text
            .split('\n')
            .map(|line| format!("{TERMINAL_BASE}{line}{TERMINAL_RESET}"))
            .collect::<Vec<String>>()
            .join("\n");
    }
    text
}

/// Python `render`: the wide table when it fits, else compact, else phone cards.
pub fn render(
    state: &State,
    plain: bool,
    color: bool,
    details: bool,
    debug: bool,
    width: Option<u16>,
) -> String {
    let text = render_wide(state, plain, color, details, debug, false);
    let longest = |rendered: &str| {
        rendered
            .split('\n')
            .map(|line| dwidth(&strip_ansi(line)))
            .max()
            .unwrap_or(0)
    };
    if let Some(width) = width.filter(|width| *width != 0) {
        let width = width as usize;
        if longest(&text) > width {
            let compact = render_wide(state, plain, color, details, debug, true);
            if longest(&compact) <= width {
                return compact;
            }
            return crate::mobile::render_mobile(state, width as u16, plain, color, details, debug);
        }
    }
    text
}
