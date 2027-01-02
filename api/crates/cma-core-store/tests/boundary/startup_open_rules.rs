use cma_core_store::startup_open_rules::*;
use cma_operation_runner::fenced_timeout::start_agent_rules::StartupProvenance;

#[test]
fn startup_open_pin_classifies_receiver_generations() {
    use StartupOpenPin::*;
    let current = StartupProvenance {
        sandbox: "sandbox",
        workspace: Some("workspace"),
        home: "home",
        generation: 3,
        boot: "current boot",
        origin: 7,
    };
    let prior = StartupProvenance {
        generation: 2,
        boot: "prior boot",
        ..current
    };
    assert_eq!(startup_open_pin(None, current), Absent);
    for (pin, expected) in [
        (current, Current),
        (prior, Closed),
        (
            StartupProvenance {
                generation: 3,
                ..prior
            },
            Conflict,
        ),
        (
            StartupProvenance {
                generation: 4,
                ..current
            },
            Corrupt,
        ),
        (
            StartupProvenance {
                generation: 0,
                ..prior
            },
            Corrupt,
        ),
        (
            StartupProvenance {
                home: "other home",
                ..prior
            },
            Corrupt,
        ),
        (
            StartupProvenance {
                workspace: None,
                ..prior
            },
            Corrupt,
        ),
        (StartupProvenance { origin: 8, ..prior }, Corrupt),
    ] {
        assert_eq!(startup_open_pin(Some(pin), current), expected);
    }
}

#[test]
fn startup_skill_failure_keeps_classes_and_messages() {
    for (failure, class, detail) in [
        (
            StartupSkillDisposition::Invalid,
            "agent_skill_invalid",
            "Resolved Agent skill material is invalid",
        ),
        (
            StartupSkillDisposition::Missing,
            "agent_skill_material_missing",
            "The retained Agent home has no pinned skill material",
        ),
        (
            StartupSkillDisposition::NotFound,
            "agent_skill_not_found",
            "An Agent profile skill is unavailable",
        ),
    ] {
        assert_eq!(startup_skill_failure_fields(failure), (class, detail));
    }
}

#[test]
fn startup_command_origin_requires_a_strict_predecessor() {
    for (operation, origin, current, valid) in [
        ("start", 1, 2, true),
        ("start", 0, 2, false),
        ("start", 2, 2, false),
        ("start", 3, 2, false),
        ("", 1, 2, false),
        (" ", u64::MAX - 1, u64::MAX, true),
    ] {
        assert_eq!(
            startup_command_origin_valid(operation, origin, current),
            valid
        );
    }
}

#[test]
fn startup_checkout_refusal_checks_the_original_effect_and_both_hex_cases() {
    assert!(startup_checkout_refusal_matches(
        Some("open"),
        "open",
        &[b'F'; 64],
        " "
    ));
    assert!(startup_checkout_refusal_matches(
        Some("open"),
        "open",
        &[b'f'; 64],
        "retained"
    ));
    assert!(!startup_checkout_refusal_matches(
        None,
        "open",
        &[b'A'; 64],
        "retained"
    ));
    assert!(!startup_checkout_refusal_matches(
        Some("open"),
        "other",
        &[b'A'; 64],
        "retained"
    ));
    assert!(!startup_checkout_refusal_matches(
        Some("open"),
        "open",
        &[b'A'; 63],
        "retained"
    ));
    assert!(!startup_checkout_refusal_matches(
        Some("open"),
        "open",
        &[b'G'; 64],
        "retained"
    ));
    assert!(!startup_checkout_refusal_matches(
        Some("open"),
        "open",
        &[b'A'; 64],
        ""
    ));
}

#[test]
fn startup_checkout_failure_preserves_the_supplied_detail() {
    assert_eq!(
        startup_checkout_failure_fields("retained"),
        (
            "agent_runtime_rejected",
            "agent_worktree_checkout_retained: ",
            "retained"
        )
    );
    assert_eq!(startup_checkout_failure_fields("").2, "");
}

#[test]
fn startup_record_skill_preserves_only_the_non_null_value() {
    let encoded = 9;
    assert_eq!(
        startup_record_skill(Some(&encoded), |value| *value == 0),
        Some(&9)
    );
    assert_eq!(startup_record_skill(Some(&0), |value| *value == 0), None);
    assert_eq!(startup_record_skill::<i32, _>(None, |_| false), None);
}

#[test]
fn startup_provenance_requires_a_positive_generation_and_lowercase_boot() {
    let lower = b"0123456789abcdef0123456789abcdef".as_slice();
    for (generation, boot, valid) in [
        (Some(5), lower, Some(5)),
        (Some(0), lower, None),
        (None, lower, None),
        (Some(5), b"0123456789abcdef0123456789ABCDEf", None),
        (Some(5), b"0123456789abcdef0123456789abcde", None),
    ] {
        assert_eq!(startup_runtime_provenance(generation, boot), valid);
    }
}

#[test]
fn startup_attachment_fields_keep_int64_bounds_and_refusal_order() {
    let limit = i64::MAX as u64;
    let above = limit + 1;
    let fields = |runtime, generation, authority, conversation_generation| {
        startup_attachment_fields(
            runtime,
            generation,
            "boot",
            "effect",
            authority,
            "conversation",
            conversation_generation,
        )
    };
    assert_eq!(
        fields(Some("runtime"), limit, 0, 7),
        Ok(StartupAttachmentFields {
            runtime_id: "runtime",
            generation: i64::MAX,
            boot_id: "boot",
            effect_key: "effect",
            authority_fence: 0,
            conversation_id: "conversation",
            conversation_generation: 7,
        })
    );
    assert_eq!(
        fields(None, above, above, above),
        Err(StartupAttachmentError::MissingRuntime)
    );
    assert_eq!(
        fields(Some("r"), above, above + 1, above + 2),
        Err(StartupAttachmentError::Unsigned(above))
    );
    assert_eq!(
        fields(Some("r"), 1, above + 1, above + 2),
        Err(StartupAttachmentError::Unsigned(above + 1))
    );
    assert_eq!(
        fields(Some("r"), 1, 2, above + 2),
        Err(StartupAttachmentError::Unsigned(above + 2))
    );
}

#[test]
fn startup_replay_requires_all_original_target_fields() {
    fn target(
        effect: &str,
        agent: &str,
        workspace: &str,
        worktree: &str,
        base: Option<&str>,
        valid: bool,
    ) {
        assert_eq!(
            startup_open_target_matches(
                StartupOpenTarget {
                    effect: "op",
                    agent: "agt",
                    workspace: "workspace",
                    worktree: "wt-1",
                    base: Some("commit")
                },
                StartupOpenTarget {
                    effect,
                    agent,
                    workspace,
                    worktree,
                    base
                },
            ),
            valid
        );
    }
    target("op", "agt", "workspace", "wt-1", Some("commit"), true);
    target("other", "agt", "workspace", "wt-1", Some("commit"), false);
    target("op", "other", "workspace", "wt-1", Some("commit"), false);
    target("op", "agt", "other", "wt-1", Some("commit"), false);
    target("op", "agt", "workspace", "wt-2", Some("commit"), false);
    target("op", "agt", "workspace", "wt-1", Some("other"), false);
    target("op", "agt", "workspace", "wt-1", None, false);
}

#[test]
fn startup_skill_material_uses_persisted_then_supplied_then_retained() {
    assert_eq!(
        startup_skill_material(Some(&[]), Some(&[2]), Some(&[3])),
        Some(&[][..])
    );
    assert_eq!(
        startup_skill_material(None, Some(&[2]), Some(&[3])),
        Some(&[2][..])
    );
    assert_eq!(
        startup_skill_material(None, None, Some(&[3])),
        Some(&[3][..])
    );
    assert_eq!(startup_skill_material::<i32>(None, None, None), None);
}

#[test]
fn startup_skill_material_refuses_an_independent_retained_disagreement() {
    assert!(startup_skill_material_agrees(
        Some(&[3]),
        None,
        &[3],
        |a, b| a == b
    ));
    assert!(!startup_skill_material_agrees(
        None,
        Some(&[4]),
        &[3],
        |a, b| a == b
    ));
    assert!(!startup_skill_material_agrees(
        Some(&[4]),
        Some(&[3]),
        &[3],
        |a, b| a == b
    ));
    assert!(startup_skill_material_agrees::<i32, _>(
        None,
        None,
        &[3],
        |a, b| a == b
    ));
}

#[test]
fn startup_skill_archive_requires_the_original_id_version_and_digest() {
    let matches = |id, version, digest| {
        startup_skill_archive_matches(
            StartupSkillArchive {
                id: "archive",
                version: Some("v1"),
                archive_sha256: "abc",
            },
            StartupSkillArchive {
                id,
                version,
                archive_sha256: digest,
            },
        )
    };
    assert!(matches("archive", Some("v1"), "abc"));
    assert!(!matches("other", Some("v1"), "abc"));
    assert!(!matches("archive", Some("v2"), "abc"));
    assert!(!matches("archive", None, "abc"));
    assert!(!matches("archive", Some("v1"), "def"));
}

#[test]
fn startup_skill_count_requires_equal_lengths() {
    assert!(startup_skill_count_matches(0, 0));
    assert!(startup_skill_count_matches(2, 2));
    assert!(!startup_skill_count_matches(1, 2));
    assert!(!startup_skill_count_matches(2, 1));
}
#[test]
fn startup_legacy_skill_count_uses_only_complete_pairs() {
    assert_eq!(startup_legacy_skill_count(2, 1), 1);
    assert_eq!(startup_legacy_skill_count(1, 2), 1);
    assert_eq!(startup_legacy_skill_count(0, usize::MAX), 0);
}

#[test]
fn startup_checkout_lease_needs_both_startup_and_rollback() {
    assert!(startup_checkout_lease_allowed(true, true));
    assert!(!startup_checkout_lease_allowed(true, false));
    assert!(!startup_checkout_lease_allowed(false, true));
}

#[test]
fn startup_legacy_skill_archive_has_no_display_name() {
    let fields = startup_legacy_skill_fields(7, &42, Some("v1"), "archive").unwrap();
    assert_eq!(
        (
            fields.source,
            *fields.id,
            fields.name,
            fields.version,
            fields.archive_sha256
        ),
        (7, 42, None, "v1", "archive")
    );
    assert!(startup_legacy_skill_fields(7, &42, None, "archive").is_none());
}

#[test]
fn startup_bson_pin_requires_the_original_value() {
    assert!(startup_retained_bson_matches(Some(&5), &5, |a, b| a == b));
    assert!(!startup_retained_bson_matches(Some(&6), &5, |a, b| a == b));
    assert!(!startup_retained_bson_matches(None, &5, |a, b| a == b));
}

#[test]
fn startup_skill_archives_are_compared_in_order_without_a_rest() {
    let archive = |id, digest| StartupSkillArchive {
        id,
        version: Some("v1"),
        archive_sha256: digest,
    };
    let first = archive("first", "abc");
    let second = archive("second", "def");
    assert!(startup_skill_archives_match(&[], &[]));
    assert!(startup_skill_archives_match(
        &[first, second],
        &[first, second]
    ));
    assert!(!startup_skill_archives_match(
        &[first, second],
        &[second, first]
    ));
    assert!(!startup_skill_archives_match(
        &[first, second],
        &[first, archive("second", "abc")]
    ));
    assert!(!startup_skill_archives_match(&[first], &[first, second]));
    assert!(!startup_skill_archives_match(&[first, second], &[first]));
}

#[test]
fn startup_skill_pin_needs_its_material_the_policy_and_the_archives() {
    let accepted = |supplied, selection: Result<(), ()>, archives| {
        startup_skill_pin_accepted(
            supplied,
            Some(&[2][..]),
            &[2],
            |left: &[i32], right: &[i32]| left == right,
            || selection,
            || archives,
        )
    };
    assert!(accepted(Some(&[2]), Ok(()), true));
    assert!(accepted(None, Ok(()), true));
    assert!(!accepted(Some(&[3]), Ok(()), true));
    assert!(!accepted(Some(&[2]), Err(()), true));
    assert!(!accepted(Some(&[2]), Ok(()), false));
    // A later answer is not asked for after a refusal.
    assert!(!startup_skill_pin_accepted(
        Some(&[3][..]),
        None,
        &[2],
        |left: &[i32], right: &[i32]| left == right,
        || -> Result<(), ()> { panic!("selection read after a changed material") },
        || panic!("archives read after a changed material"),
    ));
    assert!(!startup_skill_pin_accepted(
        None,
        None,
        &[2],
        |left: &[i32], right: &[i32]| left == right,
        || Err(()),
        || panic!("archives read after a refused selection"),
    ));
}

#[test]
fn startup_pin_replays_only_when_every_answer_holds_in_order() {
    let replays = |provenance, skills: Result<bool, &'static str>, target, selection| {
        startup_pin_replays(
            provenance,
            || skills,
            || target,
            || -> Result<u8, ()> { selection },
        )
    };
    assert_eq!(replays(true, Ok(true), true, Ok(7)), Ok(true));
    assert_eq!(replays(false, Ok(true), true, Ok(7)), Ok(false));
    assert_eq!(replays(true, Ok(false), true, Ok(7)), Ok(false));
    assert_eq!(replays(true, Ok(true), false, Ok(7)), Ok(false));
    assert_eq!(replays(true, Ok(true), true, Err(())), Ok(false));
    assert_eq!(replays(true, Err("encode"), true, Ok(7)), Err("encode"));
    // An encoding failure behind a foreign provenance is never reached.
    assert_eq!(replays(false, Err("encode"), true, Ok(7)), Ok(false));
    assert_eq!(
        startup_pin_replays(
            true,
            || Ok::<_, ()>(false),
            || panic!("target read after a changed pin"),
            || -> Result<(), ()> { panic!("selection read after a changed pin") },
        ),
        Ok(false)
    );
}
