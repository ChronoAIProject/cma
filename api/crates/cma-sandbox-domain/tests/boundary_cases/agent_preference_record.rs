use cma_sandbox_domain::agent_preference_record::valid_title;

#[test]
fn agent_titles_follow_the_unicode_scalar_rule() {
    for scalar in ["a", "é", "测", "🦀"] {
        assert!(valid_title(scalar));
        assert!(valid_title(&scalar.repeat(64)));
        assert!(!valid_title(&scalar.repeat(65)));
    }
    assert!(valid_title(&"a\u{301}".repeat(32)));
    assert!(!valid_title(&format!("{}b", "a\u{301}".repeat(32))));
    assert!(valid_title(&format!("{}🦀", "测".repeat(63))));
    assert!(valid_title("a b"));
    for name in ["", " ", " x", "x ", "\u{3000}x", "x\u{a0}", "x\ny", "x\0y"] {
        assert!(!valid_title(name), "{name:?}");
    }

    // Check every scalar at both edges and inside against the original Rust predicate.
    let original = |title: &str| {
        !title.is_empty()
            && title.trim() == title
            && title.chars().count() <= 64
            && !title.chars().any(char::is_control)
    };
    let mut name = String::with_capacity(6);
    for c in char::MIN..=char::MAX {
        name.clear();
        name.extend(['x', c, 'y']);
        for title in [&name[1..], &name[..name.len() - 1], name.as_str()] {
            assert_eq!(valid_title(title), original(title), "{title:?}");
        }
    }
}
