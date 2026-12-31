use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
use cma_trigger::agent_access_update_rules::*;

#[test]
fn access_update_requires_exact_scope_and_delivered_generation() {
    let runtime = AccessRuntime {
        boot: Some("boot"),
        id: "runtime",
        version: "version",
        generation: Some(7),
        bound_at: "bound",
    };
    let approved = || ApprovedAccessUpdate {
        runtime,
        operation_fence: Some(2),
        scope_revision: Some(7),
        generation_floor: 4,
        owner: "owner",
        services: &["github", "docs"],
        connection: Some(AccessConnection {
            service: "github",
            id: "picked",
        }),
    };
    let observed_scope = || ObservedAccessScope {
        revision: 8,
        generation_floor: 4,
        owner: "owner",
        services: &["github", "docs"],
        connection: Some(AccessConnection {
            service: "github",
            id: "picked",
        }),
    };
    let observed_update = || ObservedAccessUpdate {
        runtime: Some(runtime),
        status: SandboxStatus::Active,
        operation: Some((MajorOpKind::ReviveSandbox, 2)),
        scope: Some(observed_scope()),
    };
    assert!(access_scope_update_matches(approved(), observed_update()));
    assert!(!access_scope_update_matches(
        approved(),
        ObservedAccessUpdate {
            status: SandboxStatus::Reviving,
            ..observed_update()
        },
    ));
    for foreign in [
        ObservedAccessScope {
            owner: "foreign",
            ..observed_scope()
        },
        ObservedAccessScope {
            revision: 9,
            ..observed_scope()
        },
        ObservedAccessScope {
            services: &["docs", "github"],
            ..observed_scope()
        },
        ObservedAccessScope {
            connection: None,
            ..observed_scope()
        },
    ] {
        assert!(!access_scope_update_matches(
            approved(),
            ObservedAccessUpdate {
                scope: Some(foreign),
                ..observed_update()
            },
        ));
    }
    assert!(!access_scope_update_matches(
        ApprovedAccessUpdate {
            scope_revision: Some(u64::MAX),
            ..approved()
        },
        observed_update(),
    ));
    assert_eq!(
        access_update_evidence(Some("runtime"), None, "invalid"),
        Err("invalid")
    );
    assert_eq!(
        access_update_evidence(Some("runtime"), Some(4), "invalid"),
        Ok(("runtime", 4))
    );

    let delivered = || AccessDelivery {
        status: SandboxStatus::Active,
        checkpoint: false,
        pending_credential: false,
        work_lease: false,
        delivered: true,
        revocation_debt: false,
        credential_generation: Some(5),
        agent: "agent",
        conversation: Some("conversation"),
        conversation_generation: Some(2),
    };
    let lease = "original lease";
    assert_eq!(
        access_delivery_lease(
            "agent",
            "conversation",
            4,
            delivered(),
            Some(lease),
            "conflict"
        ),
        Ok(Some(lease)),
    );
    assert_eq!(
        access_delivery_lease::<&str, _>("agent", "conversation", 4, delivered(), None, "conflict"),
        Err("conflict"),
    );
    for waiting in [
        AccessDelivery {
            credential_generation: Some(4),
            ..delivered()
        },
        AccessDelivery {
            conversation_generation: Some(0),
            ..delivered()
        },
        AccessDelivery {
            conversation: Some("different"),
            ..delivered()
        },
        AccessDelivery {
            work_lease: true,
            ..delivered()
        },
        AccessDelivery {
            revocation_debt: true,
            ..delivered()
        },
    ] {
        assert_eq!(
            access_delivery_lease("agent", "conversation", 4, waiting, Some(lease), "conflict"),
            Ok(None),
        );
    }
}
