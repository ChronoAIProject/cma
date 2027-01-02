verus! {

pub open spec fn title_decoration(c: char) -> bool {
    c == '\u{2022}' || c == '\u{25aa}' || c == '\u{25ab}' || c == '\u{25c6}' || c == '\u{25c7}'
        || c == '\u{2605}' || c == '\u{2606}' || c == '\u{2726}' || c == '\u{2727}' || c == '\u{2728}'
}

spec fn edge_test(mode: Edge) -> spec_fn(char) -> bool {
    match mode {
        Edge::Blank => blank_cut(),
        Edge::Decoration => decoration_cut(),
        Edge::Hash => hash_cut(),
    }
}

pub open spec fn blank_cut() -> spec_fn(char) -> bool {
    |c: char| c.is_whitespace()
}

pub open spec fn decoration_cut() -> spec_fn(char) -> bool {
    |c: char| title_decoration(c)
}

pub open spec fn hash_cut() -> spec_fn(char) -> bool {
    |c: char| c == '#'
}

pub open spec fn strip_start(text: Seq<char>, cut: spec_fn(char) -> bool) -> Seq<char>
    decreases text.len(),
{
    if text.len() > 0 && cut(text.first()) {
        strip_start(text.drop_first(), cut)
    } else {
        text
    }
}

pub open spec fn strip_end(text: Seq<char>, cut: spec_fn(char) -> bool) -> Seq<char>
    decreases text.len(),
{
    if text.len() > 0 && cut(text.last()) {
        strip_end(text.drop_last(), cut)
    } else {
        text
    }
}

pub open spec fn title_trim(text: Seq<char>, decorations: bool) -> Seq<char> {
    let cut = if decorations { decoration_cut() } else { blank_cut() };
    strip_end(strip_start(text, cut), cut)
}

pub open spec fn marker(c: char) -> bool {
    c == '>' || c == '-' || c == '+' || c == '*' || c == '\u{2022}' || c == '\u{25aa}'
}

pub open spec fn markdown_start_text(original: Seq<char>) -> Seq<char> {
    let text = title_trim(original, false);
    let rest = strip_start(text, hash_cut());
    if 1 <= text.len() - rest.len() <= 6 && rest.len() > 0 && rest.first().is_whitespace() {
        strip_start(rest, blank_cut())
    } else if text.len() >= 2 && marker(text[0]) && text[1].is_whitespace() {
        strip_start(text.drop_first(), blank_cut())
    } else {
        text
    }
}

pub open spec fn markdown_end_text(original: Seq<char>) -> Seq<char> {
    let text = title_trim(original, false);
    let rest = strip_end(text, hash_cut());
    if rest.len() < text.len() && rest.len() > 0 && rest.last().is_whitespace() {
        strip_end(rest, blank_cut())
    } else {
        text
    }
}

pub open spec fn wrapper_pair(first: char, last: char) -> bool {
    let pair = (first, last);
    pair == ('"', '"') || pair == ('\'', '\'') || pair == ('`', '`') || pair == ('*', '*')
        || pair == ('_', '_') || pair == ('~', '~') || pair == ('=', '=') || pair == ('|', '|')
        || pair == ('[', ']') || pair == ('(', ')') || pair == ('{', '}')
        || pair == ('\u{201c}', '\u{201d}') || pair == ('\u{2018}', '\u{2019}')
        || pair == ('\u{00ab}', '\u{00bb}') || pair == ('\u{2039}', '\u{203a}')
        || pair == ('\u{3010}', '\u{3011}') || pair == ('\u{300c}', '\u{300d}')
        || pair == ('\u{300e}', '\u{300f}') || pair == ('\u{2014}', '\u{2014}')
}

pub open spec fn wrapper_text(text: Seq<char>) -> Seq<char> {
    if text.len() >= 2 && wrapper_pair(text.first(), text.last()) {
        text.subrange(1, text.len() - 1)
    } else {
        text
    }
}

}
