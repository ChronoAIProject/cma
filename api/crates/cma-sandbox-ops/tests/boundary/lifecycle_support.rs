use cma_operation_runner::fenced_timeout::PhaseBError;
use cma_sandbox_ops::worker::lifecycle::support_rules::*;

#[test]
fn lifecycle_roster_lineage_rule() {
    let exact = RosterEntry {
        sandbox: "sbx",
        owner: "owner",
    };
    assert!(lifecycle_roster_lineage(&[], "sbx", "owner"));
    assert!(lifecycle_roster_lineage(&[exact], "sbx", "owner"));
    let mixed = [
        RosterEntry {
            sandbox: "sbx",
            owner: "owner",
        },
        RosterEntry {
            sandbox: "sbx",
            owner: "foreign",
        },
    ];
    assert!(!lifecycle_roster_lineage(&mixed, "sbx", "owner"));
    assert!(!lifecycle_roster_lineage(
        &[RosterEntry {
            sandbox: "other",
            owner: "owner"
        }],
        "sbx",
        "owner"
    ));
}

#[test]
fn retained_store_failure_rule() {
    assert_eq!(
        retained_store_failure::<&str>(RetainedStoreFailure::Conflict),
        RetainedFailure::CustodyLost
    );
    assert_eq!(
        retained_store_failure::<&str>(RetainedStoreFailure::Missing),
        RetainedFailure::CustodyLost
    );
    assert_eq!(
        retained_store_failure(RetainedStoreFailure::Unavailable("case")),
        RetainedFailure::Unavailable("case")
    );
    assert_eq!(
        retained_store_failure(RetainedStoreFailure::Other("case")),
        RetainedFailure::Refused("case")
    );
}

#[test]
fn retained_scope_failure_rule() {
    assert_eq!(
        retained_scope_failure::<(), ()>(PhaseBError::CustodyLost),
        RetainedFailure::CustodyLost
    );
    assert_eq!(
        retained_scope_failure::<u64, ()>(PhaseBError::RetryAfter(3)),
        RetainedFailure::Unavailable("provider scope temporarily unavailable")
    );
    assert_eq!(
        retained_scope_failure::<(), u64>(PhaseBError::RetryNativeHomeAt {
            ready_at: 4,
            class: Some("fixture")
        }),
        RetainedFailure::Unavailable("provider scope temporarily unavailable")
    );
    assert_eq!(
        retained_scope_failure::<(), ()>(PhaseBError::Fatal),
        RetainedFailure::Refused("provider scope refused")
    );
    assert_eq!(
        retained_scope_failure::<(), ()>(PhaseBError::CreateCredentialExpiry),
        RetainedFailure::Refused("provider scope refused")
    );
    assert_eq!(
        retained_scope_failure::<(), ()>(PhaseBError::RetainedRuntimeUnverified),
        RetainedFailure::RetainedRuntimeUnverified
    );
}

#[test]
fn retained_provider_failure_rule() {
    use RetainedProviderFailure::*;
    for failure in [
        Unavailable,
        InputAuthorityUnavailable,
        NativeClaimNotReady,
        TransactionCleanupCapacityExhausted,
    ] {
        assert_eq!(
            retained_provider_failure(failure),
            PhaseBError::RetryAfter(1)
        );
    }
    assert_eq!(
        retained_provider_failure(StaleFence),
        PhaseBError::CustodyLost
    );
    assert_eq!(retained_provider_failure(Other), PhaseBError::Fatal);
}

#[tokio::test]
async fn retained_roster_checks_every_original_identity() {
    use cma_sandbox_ops::worker::lifecycle::support::lifecycle_agents;
    use layer2_core::{
        sandbox::store::{Page, SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS},
        AgentId, SubjectId,
    };
    use std::{collections::VecDeque, future::ready};

    let (sandbox, _) = super::runtime_authority_fixture();
    let mut original = super::skill_cases::fixture_agent();
    original.sandbox_id = sandbox.id.clone();
    original.owner = sandbox.owner.clone();
    let mut next = original.clone();
    next.id = AgentId("next".into());
    let mut foreign = next.clone();
    foreign.owner = SubjectId("foreign".into());
    for second in [next.clone(), foreign.clone()] {
        let mut returned = VecDeque::from([
            Page {
                items: vec![original.clone()],
                next: Some("page-two".into()),
            },
            Page {
                items: vec![second.clone()],
                next: None,
            },
        ]);
        let mut reads = Vec::new();
        let actual = lifecycle_agents(&sandbox, |request| {
            reads.push((request.limit, request.cursor));
            ready(Ok(returned.pop_front().expect("only two reads")))
        })
        .await;
        assert_eq!(reads, [(200, None), (200, Some("page-two".into()))]);
        if second == next {
            assert_eq!(actual.unwrap(), [original.clone(), next.clone()]);
        } else {
            assert_eq!(
                actual,
                Err(SandboxStoreError::Corrupt(
                    "sandbox lifecycle agent lineage is inconsistent".into(),
                ))
            );
        }
    }

    let mut reads = 0;
    let oversized = lifecycle_agents(&sandbox, |_| {
        reads += 1;
        assert_eq!(reads, 1);
        ready(Ok(Page {
            items: vec![foreign.clone(); MAX_SANDBOX_LIFECYCLE_AGENTS + 1],
            next: Some("never".into()),
        }))
    })
    .await;
    assert_eq!(
        oversized,
        Err(SandboxStoreError::Corrupt(
            "sandbox has too many lifecycle agents".into(),
        ))
    );
}

#[tokio::test]
async fn snapshot_read_preserves_the_original_presence_and_store_error() {
    use cma_sandbox_ops::worker::lifecycle::support::lifecycle_state_matches;
    use layer2_core::sandbox::SandboxStoreError;
    use std::future::ready;

    let (sandbox, _) = super::runtime_authority_fixture();
    assert_eq!(
        lifecycle_state_matches(&sandbox, ready(Ok(Some(sandbox.clone())))).await,
        Ok(true)
    );
    assert_eq!(
        lifecycle_state_matches(&sandbox, ready(Ok(None))).await,
        Ok(false)
    );
    let mut changed = sandbox.clone();
    changed.revision += 1;
    assert_eq!(
        lifecycle_state_matches(&sandbox, ready(Ok(Some(changed)))).await,
        Ok(false)
    );
    assert_eq!(
        lifecycle_state_matches(&sandbox, ready(Err(SandboxStoreError::Conflict))).await,
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn retained_store_and_scope_errors_keep_their_diagnostics() {
    use cma_sandbox_ops::worker::lifecycle::support::{
        retained_scope_error, retained_store_error, RetainedEffectError,
    };
    use layer2_core::sandbox::SandboxStoreError;
    use layer3_adapter::AdapterError;
    use std::time::Duration;

    let errors = super::retained_control::sandbox_store_errors_except_conflict();
    for error in std::iter::once(SandboxStoreError::Conflict).chain(errors) {
        let actual = retained_store_error(error.clone());
        match error {
            SandboxStoreError::Conflict | SandboxStoreError::NotFound => {
                assert!(matches!(actual, RetainedEffectError::CustodyLost));
            }
            SandboxStoreError::Unavailable(detail) => {
                assert!(
                    matches!(actual, RetainedEffectError::Adapter(AdapterError::Unavailable(message)) if message == detail)
                );
            }
            other => {
                assert!(
                    matches!(actual, RetainedEffectError::Adapter(AdapterError::Rejected(message)) if message == other.to_string())
                );
            }
        }
    }
    assert!(matches!(
        retained_scope_error(PhaseBError::RetryAfter(Duration::from_secs(3))),
        RetainedEffectError::Adapter(AdapterError::Unavailable(text)) if text == "provider scope temporarily unavailable"
    ));
    assert!(matches!(
        retained_scope_error(PhaseBError::RetainedRuntimeUnverified),
        RetainedEffectError::Adapter(AdapterError::Rejected(text)) if text == "the original runtime image could not be verified"
    ));
}

#[test]
fn retained_provider_errors_keep_exact_retry_and_custody() {
    use cma_sandbox_ops::worker::lifecycle::support::{
        retained_phase_b_error, RetainedEffectError,
    };
    use layer3_adapter::AdapterError;
    use std::time::Duration;

    for error in super::receiver_incarnation::all_adapter_errors() {
        let expected = match error {
            AdapterError::StaleFence { .. } => PhaseBError::CustodyLost,
            AdapterError::Unavailable(_)
            | AdapterError::InputAuthorityUnavailable(_)
            | AdapterError::NativeClaimNotReady(_)
            | AdapterError::TransactionCleanupCapacityExhausted => {
                PhaseBError::RetryAfter(Duration::from_secs(1))
            }
            _ => PhaseBError::Fatal,
        };
        assert_eq!(retained_phase_b_error(error.clone()), expected, "{error:?}");
        assert_eq!(RetainedEffectError::Adapter(error).phase_b(), expected);
    }
    assert_eq!(
        RetainedEffectError::CustodyLost.phase_b(),
        PhaseBError::CustodyLost
    );
}
