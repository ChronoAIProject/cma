use cma_conversation_domain::observed_metadata::{
    is_setup_preview, replaces_description, valid_observed_description, valid_observed_directory,
    valid_observed_turn, DescriptionOrigin, PreviewedPrompt,
};
use DescriptionOrigin::{Preview, Title, Unknown};

const ORIGINS: [DescriptionOrigin; 3] = [Unknown, Title, Preview];

#[test]
fn a_working_directory_is_absolute() {
    assert!(valid_observed_directory("/"));
    assert!(valid_observed_directory("/work/プロジェクト"));
    for path in ["", "work", " /work", "/work\n", "/a\u{85}b"] {
        assert!(!valid_observed_directory(path), "{path:?}");
    }
    assert!(valid_observed_directory(&format!("/{}", "a".repeat(4095))));
    assert!(!valid_observed_directory(&format!("/{}", "a".repeat(4096))));
    assert!(!valid_observed_directory(&format!("/{}", "é".repeat(2048))));
}

#[test]
fn a_description_is_visible_text() {
    assert!(valid_observed_description(" Review the plan "));
    for text in ["", " ", "\u{3000}", "a\tb", "a\u{7f}"] {
        assert!(!valid_observed_description(text), "{text:?}");
    }
    assert!(valid_observed_description(&"a".repeat(4096)));
    assert!(!valid_observed_description(&"a".repeat(4097)));
}

#[test]
fn a_usage_report_names_its_turn() {
    assert!(valid_observed_turn("turn-1"));
    assert!(valid_observed_turn(" "));
    assert!(!valid_observed_turn(""));
    assert!(!valid_observed_turn("turn\n1"));
    assert!(valid_observed_turn(&"a".repeat(256)));
    assert!(!valid_observed_turn(&"a".repeat(257)));
}

#[test]
fn a_title_outlasts_every_preview() {
    for held in ORIGINS {
        for setup in [false, true] {
            assert!(replaces_description(held, setup, Title));
            let open = held == Unknown || (held == Preview && setup);
            assert_eq!(replaces_description(held, setup, Preview), open);
            assert_eq!(replaces_description(held, setup, Unknown), open);
        }
    }
}

#[test]
fn only_the_setup_message_gives_a_setup_preview() {
    let prompt = |current, same_text| Some(PreviewedPrompt { current, same_text });
    for repeated in [false, true] {
        let preview =
            |prompt, setup, active| is_setup_preview(Preview, repeated, prompt, setup, active);
        assert_eq!(preview(None, None, None), repeated);
        assert_eq!(preview(None, Some(4), Some(4)), repeated);
        assert!(preview(prompt(true, true), Some(4), Some(4)));
        assert!(!preview(prompt(true, true), Some(4), Some(5)));
        assert!(!preview(prompt(true, true), Some(4), None));
        assert!(!preview(prompt(true, true), None, None));
        assert!(preview(prompt(false, true), Some(4), Some(5)));
        assert!(preview(prompt(false, true), Some(4), None));
        assert!(!preview(prompt(false, true), None, Some(4)));
        assert!(!preview(prompt(false, false), Some(4), Some(4)));
        assert!(!preview(prompt(true, false), Some(4), Some(4)));
        for origin in [Unknown, Title] {
            assert!(!is_setup_preview(
                origin,
                repeated,
                prompt(true, true),
                Some(4),
                Some(4)
            ));
        }
    }
}
