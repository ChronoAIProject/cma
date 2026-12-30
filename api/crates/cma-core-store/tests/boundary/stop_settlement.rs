use cma_core_store::sandbox_transactions::stop_settlement::{
    stop_effect_matches, stop_runtime_evidence_complete, stop_write_guard, StopAuthority,
    StopEffect, StopWriteOverflow,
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

#[test]
fn stop_write_requires_a_live_lease_even_after_the_operation_deadline() {
    let original = stop_write_guard(13, 5, 5).unwrap();
    assert_eq!(original.admitted_fence, None);
    let takeover = stop_write_guard(13, 5, 6).unwrap();
    assert_eq!(takeover.admitted_fence, Some(5));
    assert_eq!(takeover.revision, 13);
    assert_eq!((takeover.kind, takeover.phase), ("stop_agent", "executing"));
    assert_eq!(
        (takeover.live_comparison, takeover.expiry, takeover.clock),
        ("$gt", "$op_lease.lease_until_ms", "$$NOW")
    );
    assert!(matches!(
        stop_write_guard(u64::MAX, u64::MAX, 6),
        Err(StopWriteOverflow::Revision)
    ));
    assert!(matches!(
        stop_write_guard(13, u64::MAX, 6),
        Err(StopWriteOverflow::OriginFence)
    ));
    assert_eq!(
        stop_write_guard(i64::MAX as u64, u64::MAX, u64::MAX)
            .unwrap()
            .admitted_fence,
        None
    );
}
