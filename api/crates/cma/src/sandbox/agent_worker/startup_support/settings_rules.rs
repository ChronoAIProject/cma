#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("settings_rules_spec.rs");

/// Keep the observed permission and restore model and effort only from settled settings.
#[cfg_attr(verus_keep_ghost, verus_spec(choices =>
    ensures retained_attachment_choice_rule(profile_permission, stored, pending, choices)
))]
pub fn retained_attachment_choice<P, M, E>(
    profile_permission: P,
    stored: Option<(P, M, E)>,
    pending: bool,
) -> (P, Option<(M, E)>) {
    match stored {
        Some((permission, model, effort)) => (
            permission,
            if pending { None } else { Some((model, effort)) },
        ),
        None => (profile_permission, None),
    }
}

#[cfg(test)]
mod tests {
    use super::retained_attachment_choice;

    #[test]
    fn retained_choices_use_the_saved_permission_but_only_confirmed_model_and_effort() {
        let stored = ("autonomous", "pinned", "high");
        assert_eq!(
            retained_attachment_choice::<_, &str, &str>("guarded", None, false),
            ("guarded", None)
        );
        assert_eq!(
            retained_attachment_choice("guarded", Some(stored), true),
            ("autonomous", None)
        );
        assert_eq!(
            retained_attachment_choice("guarded", Some(stored), false),
            ("autonomous", Some(("pinned", "high")))
        );
    }
}
