use cma_conversation_domain::{normalize_reply_preview, reply_preview_step, ReplyPreviewStep};

#[test]
fn preview_scalar_action_preserves_space_and_the_scalar_budget() {
    use ReplyPreviewStep::{Append, Ignore, Truncate, Whitespace};

    assert_eq!(
        reply_preview_step(' ', 0, true),
        Whitespace {
            pending_space: false
        },
    );
    assert_eq!(
        reply_preview_step('\u{85}', 8, false),
        Whitespace {
            pending_space: true
        },
    );
    for hidden in [
        '\0', '\x1f', '\x7f', '\u{9f}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}',
    ] {
        assert_eq!(reply_preview_step(hidden, 240, true), Ignore);
    }
    assert_eq!(
        reply_preview_step('é', 238, true),
        Append {
            leading_space: true
        },
    );
    assert_eq!(
        reply_preview_step('é', 239, false),
        Append {
            leading_space: false
        },
    );
    assert_eq!(reply_preview_step('é', 239, true), Truncate);
    assert_eq!(reply_preview_step('é', 240, false), Truncate);
    assert_eq!(
        normalize_reply_preview("\u{202e} \n red\t\u{2066}🦀"),
        Some(("red 🦀".to_owned(), false))
    );
    let almost_full = "é".repeat(239);
    assert_eq!(
        normalize_reply_preview(&format!("{almost_full} x")),
        Some((almost_full, true))
    );
}

#[test]
fn preview_retains_only_nonempty_or_truncated_text() {
    assert_eq!(normalize_reply_preview(" \n\t\u{202e}"), None);
    assert_eq!(
        normalize_reply_preview(" text "),
        Some(("text".into(), false))
    );
    let full = "é".repeat(240);
    assert_eq!(
        normalize_reply_preview(&format!("{full}x")),
        Some((full, true))
    );
}
