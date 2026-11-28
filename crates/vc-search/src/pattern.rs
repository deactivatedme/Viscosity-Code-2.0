use regex::{Regex, RegexBuilder};
use vc_protocol::{RpcError, SearchMatch};

pub fn compile(
    query: &str,
    is_regex: bool,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Regex, RpcError> {
    if query.is_empty() {
        return Err(RpcError::invalid_params("Enter a search query"));
    }
    if query.contains(['\r', '\n']) {
        return Err(RpcError::invalid_params(
            "Multi-line search is not supported",
        ));
    }
    let mut pattern = if is_regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    if whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|error| RpcError::invalid_params(error.to_string()))
}

pub fn line_segments(content: &str) -> impl Iterator<Item = (&str, &str)> {
    content.split_inclusive('\n').map(|part| {
        if let Some(line) = part.strip_suffix("\r\n") {
            (line, "\r\n")
        } else if let Some(line) = part.strip_suffix('\n') {
            (line, "\n")
        } else {
            (part, "")
        }
    })
}

pub fn matching_line(line: &str, number: u32, regex: &Regex, limit: usize) -> Vec<SearchMatch> {
    let mut column = 0;
    let mut byte = 0;
    regex
        .find_iter(line)
        .take(limit)
        .map(|matched| {
            column += units(&line[byte..matched.start()]);
            let start_column = column + 1;
            column += units(matched.as_str());
            byte = matched.end();
            let (preview, preview_match_start, preview_match_end) =
                preview(line, matched.start(), matched.end());
            SearchMatch {
                line: number,
                start_column,
                end_column: column + 1,
                preview,
                preview_match_start,
                preview_match_end,
            }
        })
        .collect()
}

fn units(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn preview(line: &str, start: usize, end: usize) -> (String, u32, u32) {
    const WIDTH: u32 = 300;
    let trim = line.len() - line.trim_start().len();
    let trimmed = trim.min(start);
    let line = &line[trimmed..];
    let first = start - trimmed;
    let last = end - trimmed;
    let match_units = units(&line[first..last]);
    let left_padding = WIDTH.saturating_sub(match_units) / 2;
    let mut left = first;
    let mut left_units = 0;
    for (offset, character) in line[..first].char_indices().rev() {
        let next = left_units + character.len_utf16() as u32;
        if next > left_padding {
            break;
        }
        left = offset;
        left_units = next;
    }
    let mut right = left;
    let mut width = 0;
    for character in line[left..].chars() {
        let next = width + character.len_utf16() as u32;
        if next > WIDTH {
            break;
        }
        right += character.len_utf8();
        width = next;
    }
    if right == line.len() {
        for (offset, character) in line[..left].char_indices().rev() {
            let next = width + character.len_utf16() as u32;
            if next > WIDTH {
                break;
            }
            width = next;
            left_units += character.len_utf16() as u32;
            left = offset;
        }
    }
    (
        line[left..right].to_owned(),
        left_units,
        (left_units + match_units).min(width),
    )
}
