verus! {

pub open spec fn title_wrapper_pair_rule(first: char, last: char, paired: bool) -> bool {
    let symmetric = first == last && matches!(first, '"' | '\'' | '`' | '*' | '_' | '~' | '=' | '|' | '—');
    let closing = match first {
        '[' => Some(']'),
        '(' => Some(')'),
        '{' => Some('}'),
        '“' => Some('”'),
        '‘' => Some('’'),
        '«' => Some('»'),
        '‹' => Some('›'),
        '【' => Some('】'),
        '「' => Some('」'),
        '『' => Some('』'),
        _ => None,
    };
    paired == (symmetric || closing == Some(last))
}

pub open spec fn title_decorative_symbols(character: char) -> bool {
    let point = character as u32;
    point == 0x2022 || (0x25aa <= point <= 0x25ab) || (0x25c6 <= point <= 0x25c7)
        || (0x2605 <= point <= 0x2606) || (0x2726 <= point <= 0x2728)
}

pub open spec fn title_decorative_symbol_rule(character: char, decorative: bool) -> bool {
    decorative == title_decorative_symbols(character)
}

pub open spec fn title_ornament_rule(character: char, ornament: bool) -> bool {
    let markup = matches!(character, '#' | '*' | '_' | '~' | '=' | '|' | '>' | '`' | '"' | '\'');
    ornament == (character.is_whitespace() || title_decorative_symbols(character) || markup)
}

pub open spec fn title_visible_text_rule(value: &str, visible: bool) -> bool {
    visible <==> exists |i: int| 0 <= i < value@.len()
        && title_ornament_rule(#[trigger] value@[i], false)
}

pub open spec fn title_line_break_rule(character: char, is_break: bool) -> bool {
    is_break <==> character == '\r' || character == '\n'
}

pub open spec fn title_control_rule(character: char, control: bool) -> bool {
    let scalar = character as u32;
    control <==> scalar < 32 || 127 <= scalar <= 159
}

pub open spec fn title_hash_rule(character: char, is_hash: bool) -> bool {
    is_hash <==> character == '#'
}

pub open spec fn title_stable_rule(before: &str, after: &str, stable: bool) -> bool {
    stable <==> before@ == after@
}

pub open spec fn title_markdown_prefix_rule(
    hashes: usize, after_hashes: Option<char>, marker: Option<char>,
    after_marker: Option<char>, cut: Option<usize>,
) -> bool {
    let heading = 1 <= hashes <= 6
        && (after_hashes matches Some(character) && character.is_whitespace());
    let separates = after_marker matches Some(character) && character.is_whitespace();
    let ordinary = matches!(marker, Some('>' | '-' | '+' | '*'));
    let bullet = matches!(marker, Some('•' | '▪'));
    &&& heading ==> cut == Some(hashes)
    &&& !heading && separates && ordinary ==> cut == Some(1)
    &&& !heading && separates && bullet ==> cut == Some(3)
    &&& !heading && !(separates && (ordinary || bullet)) ==> cut == None
}

pub open spec fn title_markdown_suffix_rule(
    length: usize, hashes: usize, before_hashes: Option<char>, cut: Option<usize>,
) -> bool {
    &&& (cut is Some) <==> (0 < hashes <= length
        && (before_hashes matches Some(character) && character.is_whitespace()))
    &&& cut matches Some(end) ==> end as int + hashes as int == length as int
}

pub open spec fn title_wrapper_bounds_rule(
    first: char, last: char, last_offset: usize, bounds: Option<(usize, usize)>,
) -> bool {
    let width = first.len_utf8();
    &&& (bounds is Some) <==> (width <= last_offset && title_wrapper_pair_rule(first, last, true))
    &&& bounds matches Some(interior) ==> interior == (width, last_offset)
}

} // verus!
