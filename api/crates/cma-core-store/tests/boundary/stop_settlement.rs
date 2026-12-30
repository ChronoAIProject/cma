use cma_core_store::sandbox_transactions::stop_settlement::{
    stop_effect_matches, stop_runtime_evidence_complete, StopAuthority, StopEffect,
};

#[test]
fn stop_accepts_only_an_exact_zero_process_receipt() {
    let authority = StopAuthority {
        sandbox: "sandbox",
        workspace: "workspace",
        origin_fence: 3,
        write_fence: 7,
        effect: "stop",
        agent: "agent",
    };
    let exact = StopEffect {
        sandbox: "sandbox",
        workspace: Some("workspace"),
        origin_fence: 3,
        authority_fence: 7,
        effect: "stop",
        slot: "agent",
        live_processes: 0,
    };
    assert!(stop_effect_matches(authority, exact));
    for different in [
        StopEffect {
            sandbox: "other",
            ..exact
        },
        StopEffect {
            workspace: None,
            ..exact
        },
        StopEffect {
            workspace: Some("other"),
            ..exact
        },
        StopEffect {
            origin_fence: 7,
            ..exact
        },
        StopEffect {
            authority_fence: 3,
            ..exact
        },
        StopEffect {
            effect: "other",
            ..exact
        },
        StopEffect {
            slot: "other",
            ..exact
        },
        StopEffect {
            live_processes: 1,
            ..exact
        },
    ] {
        assert!(!stop_effect_matches(authority, different));
    }

    for invalid_origin in [0, 8] {
        assert!(!stop_effect_matches(
            StopAuthority {
                origin_fence: invalid_origin,
                ..authority
            },
            StopEffect {
                origin_fence: invalid_origin,
                ..exact
            },
        ));
    }
}

#[test]
fn durable_stop_requires_generation_boot_and_home() {
    assert!(stop_runtime_evidence_complete(1, "boot", "home"));
    assert!(!stop_runtime_evidence_complete(0, "boot", "home"));
    assert!(!stop_runtime_evidence_complete(1, "", "home"));
    assert!(!stop_runtime_evidence_complete(1, "boot", ""));
}
