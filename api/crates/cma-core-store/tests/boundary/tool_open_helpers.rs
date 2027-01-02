use cma_core_store::{
    agent_tool_open_identity::OpenSettlement, operation_rules::tool_open_helpers::*,
};
use cma_sandbox_domain::status::WorktreeStatus;

#[test]
fn open_subject_and_parents_require_the_original_records() {
    let agent = String::from("agent");
    let tree = String::from("tree");
    assert!(tool_open_subject(None::<&String>, |_| panic!("absent subject was read")).is_none());
    assert!(tool_open_subject(Some(&agent), |_| false).is_none());
    let subject = tool_open_subject(Some(&agent), |record| std::ptr::eq(record, &agent)).unwrap();
    assert!(std::ptr::eq(subject, &agent));
    assert!(tool_open_parent_pair(Some(&agent), None::<&String>).is_none());
    assert!(tool_open_parent_pair(None::<&String>, Some(&tree)).is_none());
    let (subject, parent) = tool_open_parent_pair(Some(&agent), Some(&tree)).unwrap();
    assert!(std::ptr::eq(subject, &agent) && std::ptr::eq(parent, &tree));
}

#[test]
fn legacy_decodes_and_lineage_refusals_keep_distinct_results() {
    assert!(tool_open_lineage(Ok::<_, &str>(())));
    assert!(!tool_open_lineage(Err("lineage mismatch")));
    assert_eq!(tool_open_decoded(Err::<&str, _>("malformed")), None);
    assert_eq!(tool_open_decoded(Ok::<_, &str>("stored")), Some("stored"));
}

#[test]
fn settlement_needs_present_conversation_and_exact_writer() {
    assert!(tool_open_settled_entry(
        WorktreeStatus::Ready,
        Some("original"),
        Some("original"),
    ));
    assert!(!tool_open_settled_entry(WorktreeStatus::Ready, None, None));
    assert!(!tool_open_settled_entry(
        WorktreeStatus::Ready,
        Some("original"),
        Some("foreign"),
    ));
    assert!(!tool_open_settled_entry(
        WorktreeStatus::Creating,
        Some("original"),
        Some("original"),
    ));
    assert!(tool_open_witness_fence(7, Some(7)));
    assert!(!tool_open_witness_fence(7, Some(6)));
    assert!(!tool_open_witness_fence(7, Some(8)));
    assert!(!tool_open_witness_fence(7, None));
}

#[test]
fn settlement_routes_restart_and_legacy_startup_independently() {
    let settlement = String::from("retained");
    assert!(matches!(
        tool_open_settled_route(Some("restart_agent"), true, true, Some(&settlement)),
        SettledOpenRoute::Restart(record) if std::ptr::eq(record, &settlement)
    ));
    assert!(matches!(
        tool_open_settled_route(Some("restart_agent"), true, true, None::<&String>),
        SettledOpenRoute::Refuse
    ));
    assert!(matches!(
        tool_open_settled_route(None, false, false, None::<&String>),
        SettledOpenRoute::Startup
    ));
    assert!(matches!(
        tool_open_settled_route(None, false, false, Some(&settlement)),
        SettledOpenRoute::Startup
    ));
    assert!(matches!(
        tool_open_settled_route(None, false, true, Some(&settlement)),
        SettledOpenRoute::Refuse
    ));
    assert!(matches!(
        tool_open_settled_route(None, true, false, Some(&settlement)),
        SettledOpenRoute::Refuse
    ));
}

#[test]
fn startup_witness_keeps_exact_receipt_and_all_original_coordinates() {
    let provenance = (5, "runtime", "workspace");
    let expected = OpenStartupExpected {
        operation: "operation",
        revision: 8,
        created_at: "created",
        originating_fence: 5,
        write_fence: 7,
        request_digest: "digest",
        effect_id: "effect",
        agent: "agent",
        conversation: Some("conversation"),
        generation: Some(2),
        path: "path",
        branch: "branch",
        base_commit: "commit",
        provenance: &provenance,
    };
    let witness = OpenStartupWitness {
        settlement: Some(OpenSettlement {
            operation: Some("operation"),
            fence: Some(7),
            generation: Some(8),
        }),
        originating_fence: Some(5),
        request_digest: Some("digest"),
        created_at: Some("created"),
        provenance: Some(&provenance),
        agent: "agent",
        effect_id: "effect",
        derived_effect: "effect",
        proof_digest: "digest",
        write_fence: 7,
        conversation: "conversation",
        generation: 2,
        path: "path",
        branch: "branch",
        base_commit: "commit",
    };
    assert!(tool_open_startup_witness(
        &expected,
        &witness,
        PartialEq::eq
    ));
    assert!(tool_open_startup_witness(
        &expected,
        &OpenStartupWitness {
            settlement: None,
            ..witness
        },
        PartialEq::eq,
    ));
    for changed in [
        OpenStartupWitness {
            originating_fence: Some(6),
            ..witness
        },
        OpenStartupWitness {
            request_digest: Some("foreign"),
            ..witness
        },
        OpenStartupWitness {
            created_at: None,
            ..witness
        },
        OpenStartupWitness {
            provenance: Some(&(5, "runtime", "foreign")),
            ..witness
        },
        OpenStartupWitness {
            agent: "foreign",
            ..witness
        },
        OpenStartupWitness {
            effect_id: "foreign",
            ..witness
        },
        OpenStartupWitness {
            derived_effect: "foreign",
            ..witness
        },
        OpenStartupWitness {
            proof_digest: "foreign",
            ..witness
        },
        OpenStartupWitness {
            write_fence: 8,
            ..witness
        },
        OpenStartupWitness {
            conversation: "foreign",
            ..witness
        },
        OpenStartupWitness {
            generation: 3,
            ..witness
        },
        OpenStartupWitness {
            path: "foreign",
            ..witness
        },
        OpenStartupWitness {
            branch: "foreign",
            ..witness
        },
        OpenStartupWitness {
            base_commit: "foreign",
            ..witness
        },
        OpenStartupWitness {
            settlement: Some(OpenSettlement {
                operation: Some("operation"),
                fence: Some(7),
                generation: Some(9),
            }),
            ..witness
        },
    ] {
        assert!(!tool_open_startup_witness(
            &expected,
            &changed,
            PartialEq::eq
        ));
    }
}

#[test]
fn restart_witness_requires_the_raw_provenance_and_exact_tag() {
    assert!(!tool_open_provenance(None, &7u8, |_, _| panic!(
        "absent provenance was read"
    )));
    assert!(!tool_open_provenance(Some(&6u8), &7u8, u8::eq));
    assert!(tool_open_provenance(Some(&7u8), &7u8, u8::eq));
    assert!(tool_open_restart_witness_tag(Some("restart")));
    assert!(!tool_open_restart_witness_tag(Some("startup")));
    assert!(!tool_open_restart_witness_tag(None));
}

#[test]
fn restart_dispatch_and_attachment_preserve_exact_identity() {
    let dispatch = || OpenRestartDispatch {
        fence: 7,
        effect: "effect",
        digest: "digest",
    };
    assert!(tool_open_restart_dispatch(
        WorktreeStatus::Ready,
        dispatch(),
        dispatch(),
        "effect"
    ));
    assert!(!tool_open_restart_dispatch(
        WorktreeStatus::Ready,
        dispatch(),
        dispatch(),
        "foreign"
    ));
    assert!(!tool_open_restart_dispatch(
        WorktreeStatus::Ready,
        dispatch(),
        OpenRestartDispatch {
            fence: 6,
            ..dispatch()
        },
        "effect",
    ));
    let attachment = || OpenRestartAttachment {
        digest: "digest",
        agent: "agent",
        conversation: Some("original"),
        live_conversation: Some("original"),
        operation: "effect",
        resume: Some("original"),
    };
    assert!(tool_open_restart_attachment(
        "digest",
        "agent",
        Some("original"),
        "effect",
        attachment()
    ));
    for observed in [
        OpenRestartAttachment {
            resume: None,
            ..attachment()
        },
        OpenRestartAttachment {
            digest: "foreign",
            ..attachment()
        },
        OpenRestartAttachment {
            live_conversation: Some("foreign"),
            ..attachment()
        },
    ] {
        assert!(!tool_open_restart_attachment(
            "digest",
            "agent",
            Some("original"),
            "effect",
            observed
        ));
    }
    assert!(tool_open_optional_text(None, None));
    assert!(!tool_open_optional_text(None, Some("original")));
    assert!(!tool_open_optional_text(Some("foreign"), Some("original")));
}
