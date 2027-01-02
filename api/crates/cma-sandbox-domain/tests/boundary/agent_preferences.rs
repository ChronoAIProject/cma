use cma_sandbox_domain::agent_preferences::{
    agent_preferences_are_empty, agent_preferences_for_creation,
    agent_preferences_valid_at_admission, valid_agent_preferences, AgentPreferenceOrigin::*,
    AgentPreferencesView,
};

fn preferences(title: Option<&str>, revision: u64) -> AgentPreferencesView<'_> {
    AgentPreferencesView { title, revision }
}

#[test]
fn default_requires_an_absent_title_and_zero_revision() {
    assert!(agent_preferences_are_empty(preferences(None, 0)));
    assert!(!agent_preferences_are_empty(preferences(None, 1)));
    assert!(!agent_preferences_are_empty(preferences(Some(""), 0)));
}

#[test]
fn stored_title_uses_unicode_scalar_count_independent_of_revision() {
    assert!(valid_agent_preferences(preferences(None, u64::MAX)));
    let title = "é".repeat(64);
    assert!(valid_agent_preferences(preferences(Some(&title), u64::MAX)));
    assert!(!valid_agent_preferences(preferences(
        Some(&format!("{title}a")),
        0,
    )));
    for invalid in ["", " trailing or leading", "trailing ", "bad\u{0085}title"] {
        assert!(!valid_agent_preferences(preferences(Some(invalid), 0)));
    }
}

#[test]
fn creation_preserves_both_titles_and_the_original_origin_rules() {
    let missing = agent_preferences_for_creation(None, None, Trigger, u64::MAX).unwrap();
    assert_eq!(missing.stored_title, None);
    assert!(agent_preferences_are_empty(missing.preferences));

    for origin in [Manual, Lifecycle] {
        let created =
            agent_preferences_for_creation(Some("**Agent**"), Some("Agent"), origin, 0).unwrap();
        assert_eq!(created.stored_title, Some("Agent"));
        assert_eq!(created.preferences.title, Some("**Agent**"));
        assert_eq!(created.preferences.revision, 0);
    }
    for origin in [WorkspaceProfile, Trigger] {
        assert!(
            agent_preferences_for_creation(Some("**Agent**"), Some("Agent"), origin, 0).is_none()
        );
        let clean =
            agent_preferences_for_creation(Some("Agent"), Some("Agent"), origin, 0).unwrap();
        assert_eq!(clean.stored_title, Some("Agent"));
        assert!(agent_preferences_are_empty(clean.preferences));
    }
    assert!(agent_preferences_for_creation(Some("Agent"), Some("Agent"), Manual, 1).is_none());
    assert!(agent_preferences_for_creation(Some("Agent"), None, Manual, 0).is_none());
    assert!(agent_preferences_for_creation(Some(" Agent"), Some("Agent"), Manual, 0).is_none());
}

#[test]
fn admission_needs_both_the_cooked_title_and_the_reconstructed_preferences() {
    assert!(agent_preferences_valid_at_admission(
        preferences(None, 0),
        Some("original"),
        None,
        Trigger,
    ));
    assert!(!agent_preferences_valid_at_admission(
        preferences(None, 1),
        None,
        None,
        Manual,
    ));
    let named = preferences(Some("**Agent**"), 0);
    assert!(agent_preferences_valid_at_admission(
        named,
        Some("Agent"),
        Some("Agent"),
        Manual,
    ));
    assert!(!agent_preferences_valid_at_admission(
        named,
        Some("Other"),
        Some("Agent"),
        Manual,
    ));
    assert!(!agent_preferences_valid_at_admission(
        named,
        Some("**Agent**"),
        Some("**Agent**"),
        Manual,
    ));
    assert!(!agent_preferences_valid_at_admission(
        named,
        Some("Agent"),
        Some("Agent"),
        WorkspaceProfile,
    ));
}
