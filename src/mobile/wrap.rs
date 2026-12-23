//! Word wrapping for the phone-width renderer, split out of `src/mobile.rs`
//! by card `split-mobile`.

use crate::width::dwidth;

/// Python `str.expandtabs(8)`: tab stops are character columns, not cells.
fn expand_tabs(text: &str) -> String {
    let mut out = String::new();
    let mut column = 0usize;
    for ch in text.chars() {
        match ch {
            '\t' => {
                let spaces = 8 - column % 8;
                for _ in 0..spaces {
                    out.push(' ');
                }
                column += spaces;
            }
            '\n' | '\r' => {
                out.push(ch);
                column = 0;
            }
            other => {
                out.push(other);
                column += 1;
            }
        }
    }
    out
}

/// Python `_munge_whitespace`: expand tabs, then map ASCII whitespace to spaces.
fn munge_whitespace(text: &str) -> String {
    expand_tabs(text)
        .chars()
        .map(|ch| match ch {
            '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' => ' ',
            other => other,
        })
        .collect()
}

/// Python `_split` with `break_on_hyphens=False`: words and whitespace runs.
fn split_chunks(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_is_space: Option<bool> = None;
    for ch in text.chars() {
        let is_space = ch.is_whitespace();
        match current_is_space {
            Some(value) if value != is_space => {
                chunks.push(std::mem::take(&mut current));
                current.push(ch);
            }
            _ => current.push(ch),
        }
        current_is_space = Some(is_space);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Python `_handle_long_word`, with `break_on_hyphens=False`.
fn handle_long_word(
    chunks: &mut Vec<String>,
    cur_line: &mut Vec<String>,
    cur_len: usize,
    width: usize,
) {
    let space_left = if width < 1 {
        1
    } else {
        width.saturating_sub(cur_len)
    };
    let last = chunks.len() - 1;
    let chunk: Vec<char> = chunks[last].chars().collect();
    let mut end = space_left;
    if end >= chunk.len() {
        end = chunk.len().saturating_sub(1);
    }
    let head: String = chunk[..end].iter().collect();
    let tail: String = chunk[end..].iter().collect();
    if cur_line.is_empty() {
        chunks[last] = tail;
        cur_line.push(head);
    } else {
        cur_line.push(head);
        chunks.push(tail);
    }
}

/// Python `textwrap.wrap(width, break_long_words=True, break_on_hyphens=False)`.
fn textwrap_wrap(text: &str, width: usize) -> Vec<String> {
    let munged = munge_whitespace(text);
    let mut chunks = split_chunks(&munged);
    chunks.reverse();
    let mut lines: Vec<String> = Vec::new();
    while !chunks.is_empty() {
        let mut cur_line: Vec<String> = Vec::new();
        let mut cur_len = 0usize;
        let indent = "";
        if chunks
            .last()
            .map(|chunk| chunk.trim().is_empty())
            .unwrap_or(false)
            && !lines.is_empty()
        {
            chunks.pop();
        }
        while let Some(chunk) = chunks.last() {
            let length = chunk.chars().count();
            if cur_len + length <= width {
                cur_line.push(chunk.clone());
                chunks.pop();
                cur_len += length;
            } else {
                break;
            }
        }
        if let Some(last) = chunks.last() {
            if last.chars().count() > width {
                handle_long_word(&mut chunks, &mut cur_line, cur_len, width);
            }
        }
        if let Some(last) = cur_line.last() {
            if last.trim().is_empty() {
                cur_line.pop();
            }
        }
        if !cur_line.is_empty() {
            lines.push(format!("{indent}{}", cur_line.concat()));
        }
    }
    lines
}

/// Python `wrap_text`: word-wrap one line so indented text never exceeds `width`.
pub fn wrap_text(text: &str, width: usize, indent: &str) -> Vec<String> {
    let avail = width.saturating_sub(dwidth(indent)).max(8);
    let mut out = Vec::new();
    for row in text.split('\n') {
        let lines = textwrap_wrap(row, avail);
        if lines.is_empty() {
            out.push(indent.to_string());
            continue;
        }
        for line in lines {
            out.push(format!("{indent}{line}"));
        }
    }
    out
}

/// Python `wrap_tokens`: join short fields with separators, wrapping on overflow.
pub fn wrap_tokens(
    tokens: &[String],
    width: usize,
    indent: &str,
    cont_indent: &str,
    sep: &str,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for token in tokens {
        if token.is_empty() {
            continue;
        }
        if current.is_empty() {
            current = token.clone();
            continue;
        }
        let lead = if lines.is_empty() {
            indent
        } else {
            cont_indent
        };
        if dwidth(&format!("{lead}{current}{sep}{token}")) <= width {
            current.push_str(sep);
            current.push_str(token);
        } else {
            lines.push(format!("{indent}{current}"));
            current = token.clone();
        }
    }
    if !current.is_empty() {
        let prefix = if lines.is_empty() {
            indent
        } else {
            cont_indent
        };
        lines.push(format!("{prefix}{current}"));
    }
    let mut out = Vec::new();
    for line in lines {
        let stripped = line.trim_start_matches(' ');
        let pad_by = line.chars().count() - stripped.chars().count();
        if dwidth(&line) <= width {
            out.push(line);
            continue;
        }
        out.extend(wrap_text(stripped, width, &" ".repeat(pad_by)));
    }
    out
}
