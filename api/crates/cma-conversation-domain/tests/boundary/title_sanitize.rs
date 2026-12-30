use cma_conversation_domain::{
    is_decorative_symbol, is_ornament, is_wrapper_pair, sanitized_title,
};

#[test]
fn title_wrapper_pairs_match_their_exact_closing_delimiters() {
    for (opening, closing) in [
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
        ('*', '*'),
        ('_', '_'),
        ('~', '~'),
        ('=', '='),
        ('|', '|'),
        ('[', ']'),
        ('(', ')'),
        ('{', '}'),
        ('“', '”'),
        ('‘', '’'),
        ('«', '»'),
        ('‹', '›'),
        ('【', '】'),
        ('「', '」'),
        ('『', '』'),
        ('—', '—'),
    ] {
        assert!(is_wrapper_pair(opening, closing));
        if opening != closing {
            assert!(!is_wrapper_pair(closing, opening));
            let title = format!("{opening} title {closing}");
            assert_eq!(sanitized_title(&title, 64).as_deref(), Some("title"));
        }
    }
    assert!(!is_wrapper_pair('x', 'x'));
    assert!(!is_wrapper_pair('(', ']'));
}

#[test]
fn title_decorations_use_the_published_symbol_set() {
    for character in ['•', '▪', '▫', '◆', '◇', '★', '☆', '✦', '✧', '✨'] {
        assert!(is_decorative_symbol(character));
        assert_eq!(
            sanitized_title(&format!("{character} title {character}"), 64).as_deref(),
            Some("title")
        );
    }
    for character in [
        '\u{2021}', '\u{2023}', '\u{25a9}', '\u{25ac}', '\u{25c5}', '\u{25c8}', '\u{2604}',
        '\u{2607}', '\u{2725}', '\u{2729}', 'x',
    ] {
        assert!(!is_decorative_symbol(character));
    }
}

#[test]
fn ornament_only_titles_have_no_visible_text() {
    for character in [
        ' ', '\n', '\u{85}', '•', '#', '*', '_', '~', '=', '|', '>', '`', '"', '\'',
    ] {
        assert!(is_ornament(character));
    }
    for character in ['界', '3', '!', '(', ']'] {
        assert!(!is_ornament(character));
    }
    assert_eq!(sanitized_title(" ### ** ★ **", 64), None);
    assert_eq!(
        sanitized_title(" ### ** First title ** ###\nignored", 64).as_deref(),
        Some("First title *")
    );
    assert_eq!(sanitized_title(" 世界世界 ", 3).as_deref(), Some("世界世"));
    assert_eq!(sanitized_title("visible", 0), None);
}
