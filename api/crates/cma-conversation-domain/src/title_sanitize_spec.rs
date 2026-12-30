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

} // verus!
