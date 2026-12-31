#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_sanitize_spec.rs");

// formal: core — Apply the first-line, delimiter and visible-text rules to the title text. | title_sanitize::title_has_visible_text
pub fn sanitized_title(value: &str, limit: usize) -> Option<String> {
    let first_line = value.split(title_line_break).next().unwrap_or_default();
    let filtered = first_line
        .chars()
        .filter(|character| !title_control(*character))
        .collect::<String>();
    let mut candidate = filtered.trim().to_owned();

    loop {
        let previous = candidate.clone();
        candidate = strip_markdown_prefix(&candidate).trim().to_owned();
        candidate = strip_markdown_suffix(&candidate).trim().to_owned();
        candidate = strip_balanced_wrapper(&candidate)
            .unwrap_or(&candidate)
            .trim()
            .trim_matches(is_decorative_symbol)
            .trim()
            .to_owned();
        if title_stable(&previous, &candidate) {
            break;
        }
    }

    let visible = title_has_visible_text(&candidate);
    if !visible {
        return None;
    }
    let bounded = candidate.chars().take(limit).collect::<String>();
    let bounded = bounded.trim().trim_matches(is_decorative_symbol).trim();
    title_has_visible_text(bounded).then(|| bounded.to_owned())
}

// formal: core — Apply the selected Markdown prefix cut to the original text. | title_sanitize::title_markdown_prefix
fn strip_markdown_prefix(value: &str) -> &str {
    let value = value.trim();
    let hashes = value
        .chars()
        .take_while(|character| title_hash(*character))
        .count();
    let mut markers = value.chars();
    let marker = markers.next();
    let following = markers.next();
    let after_hashes = value[hashes..].chars().next();
    let cut = title_markdown_prefix(hashes, after_hashes, marker, following);
    match cut {
        Some(cut) => value[cut..].trim_start(),
        None => value,
    }
}

// formal: core — Apply the selected trailing hash cut to the original text. | title_sanitize::title_markdown_suffix
fn strip_markdown_suffix(value: &str) -> &str {
    let value = value.trim();
    let reverse = value.chars().rev();
    let hashes = reverse
        .clone()
        .take_while(|character| title_hash(*character))
        .count();
    let before_hashes = reverse.clone().nth(hashes);
    let cut = title_markdown_suffix(value.len(), hashes, before_hashes);
    match cut {
        Some(end) => value[..end].trim_end(),
        None => value,
    }
}

// formal: core — Apply the checked interior of the exact opening and closing pair. | title_sanitize::title_wrapper_bounds
fn strip_balanced_wrapper(value: &str) -> Option<&str> {
    let mut characters = value.char_indices();
    let (_, first) = characters.next()?;
    let (last_index, last) = characters.next_back()?;
    let bounds = title_wrapper_bounds(first, last, last_index);
    let (start, end) = bounds?;
    Some(value[start..end].trim())
}

#[cfg_attr(verus_keep_ghost, verus_spec(is_break => ensures title_line_break_rule(character, is_break)))]
pub fn title_line_break(character: char) -> bool {
    matches!(character, '\r' | '\n')
}

#[cfg_attr(verus_keep_ghost, verus_spec(control => ensures title_control_rule(character, control)))]
pub fn title_control(character: char) -> bool {
    matches!(character as u32, 0..=31 | 127..=159)
}

#[cfg_attr(verus_keep_ghost, verus_spec(is_hash => ensures title_hash_rule(character, is_hash)))]
pub fn title_hash(character: char) -> bool {
    character == '#'
}

#[cfg_attr(verus_keep_ghost, verus_spec(stable => ensures title_stable_rule(before, after, stable)))]
pub fn title_stable(before: &str, after: &str) -> bool {
    before == after
}

#[cfg_attr(verus_keep_ghost, verus_spec(cut => ensures title_markdown_prefix_rule(hashes, after_hashes, marker, after_marker, cut)))]
pub fn title_markdown_prefix(
    hashes: usize,
    after_hashes: Option<char>,
    marker: Option<char>,
    after_marker: Option<char>,
) -> Option<usize> {
    if 1 <= hashes
        && hashes <= 6
        && matches!(after_hashes, Some(character) if character.is_whitespace())
    {
        return Some(hashes);
    }
    if !matches!(after_marker, Some(character) if character.is_whitespace()) {
        return None;
    }
    match marker {
        Some('>' | '-' | '+' | '*') => Some(1),
        Some('•' | '▪') => Some(3),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(cut => ensures title_markdown_suffix_rule(length, hashes, before_hashes, cut)))]
pub fn title_markdown_suffix(
    length: usize,
    hashes: usize,
    before_hashes: Option<char>,
) -> Option<usize> {
    if hashes > 0 && matches!(before_hashes, Some(character) if character.is_whitespace()) {
        length.checked_sub(hashes)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures title_wrapper_bounds_rule(first, last, last_offset, bounds)))]
pub fn title_wrapper_bounds(first: char, last: char, last_offset: usize) -> Option<(usize, usize)> {
    let width = first.len_utf8();
    if last_offset >= width && is_wrapper_pair(first, last) {
        Some((width, last_offset))
    } else {
        None
    }
}

// Rule — Strip only a symmetric title delimiter or an opener with its exact right delimiter.
#[cfg_attr(verus_keep_ghost, verus_spec(paired => ensures title_wrapper_pair_rule(first, last, paired)))]
pub fn is_wrapper_pair(first: char, last: char) -> bool {
    matches!(
        (first, last),
        ('"', '"')
            | ('\'', '\'')
            | ('`', '`')
            | ('*', '*')
            | ('_', '_')
            | ('~', '~')
            | ('=', '=')
            | ('|', '|')
            | ('[', ']')
            | ('(', ')')
            | ('{', '}')
            | ('\u{201c}', '\u{201d}')
            | ('\u{2018}', '\u{2019}')
            | ('\u{00ab}', '\u{00bb}')
            | ('\u{2039}', '\u{203a}')
            | ('\u{3010}', '\u{3011}')
            | ('\u{300c}', '\u{300d}')
            | ('\u{300e}', '\u{300f}')
            | ('\u{2014}', '\u{2014}')
    )
}

// Rule — Only the designated bullet, diamond and star symbols may be trimmed as decoration.
#[cfg_attr(verus_keep_ghost, verus_spec(decorative => ensures title_decorative_symbol_rule(character, decorative)))]
pub fn is_decorative_symbol(character: char) -> bool {
    matches!(
        character,
        '\u{2022}'
            | '\u{25aa}'
            | '\u{25ab}'
            | '\u{25c6}'
            | '\u{25c7}'
            | '\u{2605}'
            | '\u{2606}'
            | '\u{2726}'
            | '\u{2727}'
            | '\u{2728}'
    )
}

// Rule — Whitespace, designated decorations and title markup punctuation alone carry no title text.
#[cfg_attr(verus_keep_ghost, verus_spec(ornament => ensures title_ornament_rule(character, ornament)))]
pub fn is_ornament(character: char) -> bool {
    character.is_whitespace()
        || is_decorative_symbol(character)
        || matches!(
            character,
            '#' | '*' | '_' | '~' | '=' | '|' | '>' | '`' | '"' | '\''
        )
}

// Rule — A title has text only when at least one scalar is neither whitespace nor an ornament.
#[cfg_attr(verus_keep_ghost, verus_spec(visible => ensures title_visible_text_rule(value, visible)))]
pub fn title_has_visible_text(value: &str) -> bool {
    value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(visible: bool => ensures title_ornament_rule(character, !visible)))]
        |character: char| !is_ornament(character),
    )
}
