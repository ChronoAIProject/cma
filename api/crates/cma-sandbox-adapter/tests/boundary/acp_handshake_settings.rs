use cma_sandbox_adapter::acp_handshake_settings::{
    handshake_settings_allowed, handshake_text_allowed,
};

#[test]
fn handshake_text_matches_original_path_and_mode_grammar() {
    let maximum_path = format!("/{}", "é".repeat(2_047) + "x");
    let maximum_mode = "é".repeat(64);
    for path in [
        "",
        "/",
        "relative",
        "/space ",
        "/\u{85}",
        &maximum_path,
        &(maximum_path.clone() + "x"),
    ] {
        let original = !path.is_empty()
            && path.len() <= 4_096
            && path.starts_with('/')
            && !path.chars().any(char::is_control);
        assert_eq!(handshake_text_allowed(path, true), original, "{path:?}");
    }
    for mode in [
        "",
        "accept once",
        "\u{a0}ask",
        "ask\u{3000}",
        "a\u{7f}b",
        "a\u{200b}b",
        &maximum_mode,
        &(maximum_mode.clone() + "x"),
    ] {
        let original = !mode.is_empty()
            && mode.len() <= 128
            && mode.trim() == mode
            && !mode.chars().any(char::is_control);
        assert_eq!(handshake_text_allowed(mode, false), original, "{mode:?}");
    }
}

#[test]
fn handshake_settings_checks_recovered_context_before_initialization() {
    for sequence in [None, Some(0), Some(1), Some(u64::MAX)] {
        for refresh in [false, true] {
            for prompt in [false, true] {
                let expected = sequence.is_none_or(|sequence| sequence > 0 && refresh && !prompt);
                assert_eq!(
                    handshake_settings_allowed("/", Some("ask"), sequence, refresh, prompt),
                    expected
                );
                assert!(!handshake_settings_allowed(
                    "relative",
                    Some("ask"),
                    sequence,
                    refresh,
                    prompt
                ));
                assert!(!handshake_settings_allowed(
                    "/",
                    Some("ask "),
                    sequence,
                    refresh,
                    prompt
                ));
            }
        }
    }
}
