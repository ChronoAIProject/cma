use cma_sandbox_domain::agent_title::{
    sanitize_agent_title, sanitized_title, validate_agent_title, TitleRejection,
};

#[test]
fn title_cleanup_preserves_the_original_scalar_order() {
    for (raw, limit, expected) in [
        ("  ### **“First\tTitle”** ###\rDiscard", 64, Some("FirstTitle")),
        (" ## • 「**Title**」 ###\nDiscard", 64, Some("Title")),
        ("  >>>\u{2003}[\"Title\"]  ###\rsecond", 64, Some(">>>\u{2003}[\"Title\"]")),
        ("####### Kept", 64, Some("####### Kept")),
        ("###### Removed", 64, Some("Removed")),
        ("#No space", 64, Some("#No space")),
        ("Title# ", 64, Some("Title#")),
        ("Title ### ", 64, Some("Title")),
        ("★ Title ✨", 2, Some("Ti")),
        ("★界é", 1, Some("界")),
        ("**a", 2, None),
        ("✓", 0, None),
        ("---", 64, Some("---")),
        ("\r\nignored", 64, None),
        ("\u{0085}⚑", 64, Some("⚑")),
    ] {
        assert_eq!(sanitized_title(raw, limit).as_deref(), expected, "{raw:?}");
    }
}

#[test]
fn title_validation_preserves_refusal_order_and_fixed_point() {
    use TitleRejection::*;

    assert_eq!(validate_agent_title(""), Err(Empty));
    assert_eq!(validate_agent_title(&format!("{}\0", "界".repeat(64))), Err(TooLong));
    assert_eq!(validate_agent_title(" •\u{0085} Title "), Err(ContainsControl));
    assert_eq!(validate_agent_title("**Title**"), Err(NotSanitized));
    assert_eq!(validate_agent_title("####### Kept"), Ok(()));
    assert_eq!(validate_agent_title(&"界".repeat(64)), Ok(()));
}

#[test]
fn sanitizing_returns_only_the_exact_validated_title() {
    assert_eq!(sanitize_agent_title(" > \"Title\" \nDiscard").as_deref(), Some("Title"));
    assert_eq!(sanitize_agent_title("✨ #"), None);
    let truncated = format!("[{}] suffix", "x".repeat(62));
    assert_eq!(sanitize_agent_title(&truncated), None);
}
