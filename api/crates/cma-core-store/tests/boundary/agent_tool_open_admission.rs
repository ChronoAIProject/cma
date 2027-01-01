use cma_core_store::agent_tool_open_admission::{
    tool_open_agent_qualified, tool_open_is_published, tool_open_options_match,
    tool_open_restart_settled, tool_open_runtime_matches, ObservedOpenRuntime, OpenQualification,
};
use cma_core_store::agent_tool_open_identity::OpenSettlement;
use cma_core_store::restart_ready_custody::RetainedRuntime;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};

#[test]
fn open_options_keep_the_requested_conversation_and_lazy_options() {
    let requested = 11;
    let same = |requested: &u64, observed: u64| *requested == observed;
    assert!(tool_open_options_match(
        true,
        &requested,
        || 11,
        same,
        None,
        Some("old")
    ));
    assert!(!tool_open_options_match(
        true,
        &requested,
        || 11,
        same,
        Some("old"),
        None
    ));
    assert!(!tool_open_options_match(
        true,
        &requested,
        || 12,
        same,
        Some("old"),
        Some("old")
    ));
    assert!(!tool_open_options_match(
        false,
        &requested,
        || panic!("invalid digest must not read options"),
        same,
        None,
        None,
    ));
}

#[test]
fn published_open_needs_the_same_present_generation() {
    assert!(tool_open_is_published(true, || (Some(16), Some(16))));
    assert!(tool_open_is_published(true, || (Some(0), Some(0))));
    assert!(!tool_open_is_published(true, || (Some(15), Some(16))));
    assert!(!tool_open_is_published(true, || (None, None)));
    assert!(!tool_open_is_published(false, || {
        panic!("unmatched Open must not read its generation")
    }));
}

#[test]
fn qualified_open_needs_both_digests_and_current_parents() {
    let facts = || OpenQualification {
        lineage_valid: true,
        stop_requested: false,
        workspace_status: Some(WorkspaceStatus::Ready),
        sandbox_status: SandboxStatus::Active,
        originating_fence: 7,
        write_fence: 7,
        effect_id: &[b'a'; 64],
        request_digest: &[b'1'; 64],
    };
    assert!(tool_open_agent_qualified(facts(), || true));
    assert!(!tool_open_agent_qualified(
        OpenQualification {
            request_digest: &[b'F'; 64],
            ..facts()
        },
        || true,
    ));
    assert!(!tool_open_agent_qualified(
        OpenQualification {
            write_fence: 6,
            ..facts()
        },
        || true
    ));
    assert!(!tool_open_agent_qualified(
        OpenQualification {
            stop_requested: true,
            ..facts()
        },
        || panic!("stop must prevent the runtime read"),
    ));
}

#[test]
fn runtime_checks_workspace_and_boot_before_reading_home() {
    let boot = "0123456789abcdef0123456789abcdef";
    let retained = RetainedRuntime {
        sandbox: "sandbox",
        generation: 9,
        boot,
    };
    let binding = ObservedOpenRuntime {
        sandbox: "sandbox",
        generation: Some(9),
        boot: Some(boot),
    };
    assert!(tool_open_runtime_matches(
        Some("workspace"),
        Some("workspace"),
        retained,
        "home",
        || Some(binding),
        || Some("home".into()),
    ));
    assert!(!tool_open_runtime_matches(
        Some("workspace"),
        Some("workspace"),
        retained,
        "home",
        || Some(binding),
        || Some("other".into()),
    ));
    assert!(!tool_open_runtime_matches(
        Some("workspace"),
        Some("foreign"),
        retained,
        "home",
        || panic!("foreign Workspace must not read the runtime"),
        || panic!("foreign Workspace must not read the Home"),
    ));
    let upper = "0123456789ABCDEF0123456789ABCDEF";
    assert!(!tool_open_runtime_matches(
        Some("workspace"),
        Some("workspace"),
        RetainedRuntime {
            boot: upper,
            ..retained
        },
        "home",
        || Some(ObservedOpenRuntime {
            boot: Some(upper),
            ..binding
        }),
        || panic!("invalid boot must not read the Home"),
    ));
}

#[test]
fn restart_settlement_keeps_the_first_reached_error() {
    let settlement = OpenSettlement {
        operation: Some("op"),
        fence: Some(19),
        generation: Some(29),
    };
    assert_eq!(
        tool_open_restart_settled(
            Some("foreign"),
            "op",
            19,
            29,
            || panic!("wrong operation must not read settlement"),
            || Err(17),
            || Err(41)
        ),
        Ok(false),
    );
    assert_eq!(
        tool_open_restart_settled(
            Some("op"),
            "op",
            18,
            29,
            || settlement,
            || panic!("wrong fence must not read dispatch"),
            || Err(41)
        ),
        Ok(false),
    );
    assert_eq!(
        tool_open_restart_settled(
            Some("op"),
            "op",
            19,
            29,
            || settlement,
            || Err(17),
            || panic!("dispatch error must precede finality")
        ),
        Err(17),
    );
    assert_eq!(
        tool_open_restart_settled(
            Some("op"),
            "op",
            19,
            29,
            || settlement,
            || Ok(true),
            || Err(41)
        ),
        Err(41),
    );
    assert_eq!(
        tool_open_restart_settled(
            Some("op"),
            "op",
            19,
            29,
            || settlement,
            || Ok(true),
            || Ok::<_, u64>(true)
        ),
        Ok(true),
    );
}
