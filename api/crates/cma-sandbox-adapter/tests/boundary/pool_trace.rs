#[test]
fn pool_trace_retains_attempt_order_and_unanswered_tail() {
    use cma_sandbox_adapter::v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite::*};
    use cma_sandbox_adapter::{
        create_disposition, CreateDisposition, CreateEvidence, CreatePolicy,
    };

    let mut trace = PoolReconcileTrace::default();
    assert_eq!(trace.writes_label(), "none");
    let decision = PoolWriteDecision::Unchanged {
        pool_uid: Some("retained".into()),
    };
    trace.pool = Some(decision.clone());

    let status = |code| {
        create_disposition(
            CreatePolicy::Pool,
            CreateEvidence::Status {
                code,
                reason: "Fixture",
            },
        )
    };
    trace.create_sent(NetworkPolicyCreate);
    trace.create_answered(NetworkPolicyCreate, status(408));
    trace.create_sent(TemplateCreate);
    trace.create_answered(TemplateCreate, status(503));
    trace.create_answered(
        TemplateCreate,
        create_disposition(CreatePolicy::Pool, CreateEvidence::OtherFailure),
    );
    trace.create_answered(NetworkPolicyCreate, CreateDisposition::Applied);
    assert_eq!(
        trace.creates_unanswered,
        [NetworkPolicyCreate, TemplateCreate]
    );
    trace.create_answered(TemplateCreate, status(499));
    trace.create_sent(PoolCreate);
    trace.create_answered(PoolCreate, CreateDisposition::Applied);
    trace.writes_attempted.push(PoolPatch);

    assert_eq!(trace.creates_unanswered, [NetworkPolicyCreate]);
    assert_eq!(
        trace.writes_attempted,
        [NetworkPolicyCreate, TemplateCreate, PoolCreate, PoolPatch]
    );
    assert_eq!(
        trace.writes_label(),
        "networkpolicy_create,template_create,pool_create,pool_patch"
    );
    assert_eq!(trace.pool, Some(decision));
}

#[test]
fn pool_trace_preserves_refusal_evidence_and_priority() {
    use cma_sandbox_adapter::v2_trace::PoolWriteDecision;

    let uid = Some("pool-original".to_owned());
    let deleting = PoolWriteDecision::refusal(uid.clone(), true, 7, Some(11)).unwrap();
    assert_eq!(
        deleting,
        PoolWriteDecision::RefusedDeleting {
            pool_uid: uid.clone()
        }
    );
    assert_eq!(deleting.as_str(), "refused_deleting");
    assert_eq!(deleting.observed_fence(), None);
    assert_eq!(deleting.pool_uid(), Some("pool-original"));

    let stale = PoolWriteDecision::refusal(uid.clone(), false, 7, Some(11)).unwrap();
    assert_eq!(
        stale,
        PoolWriteDecision::RefusedStaleFence {
            pool_uid: uid.clone(),
            held_fence: 7,
            observed_fence: 11,
        }
    );
    assert_eq!(stale.as_str(), "refused_stale_fence");
    assert_eq!(stale.observed_fence(), Some(11));
    assert_eq!(stale.pool_uid(), Some("pool-original"));
    for observed in [None, Some(6), Some(7)] {
        assert_eq!(
            PoolWriteDecision::refusal(uid.clone(), false, 7, observed),
            None
        );
    }
    assert_eq!(
        PoolWriteDecision::Unchanged { pool_uid: None }.as_str(),
        "unchanged"
    );
    let written = PoolWriteDecision::Written { pool_uid: uid };
    assert_eq!(written.as_str(), "written");
    assert_eq!(written.pool_uid(), Some("pool-original"));
    assert_eq!(written.observed_fence(), None);
}

#[test]
fn pool_deletion_precedes_a_newer_fence_and_equality_allows_replay() {
    use cma_sandbox_adapter::v2_trace::PoolWriteDecision;

    let uid = Some("original-pool".to_owned());
    assert_eq!(
        PoolWriteDecision::refusal(uid.clone(), true, 8, Some(9)),
        Some(PoolWriteDecision::RefusedDeleting {
            pool_uid: uid.clone()
        }),
    );
    assert_eq!(
        PoolWriteDecision::refusal(uid.clone(), false, 8, Some(9)),
        Some(PoolWriteDecision::RefusedStaleFence {
            pool_uid: uid.clone(),
            held_fence: 8,
            observed_fence: 9,
        }),
    );
    let deleting = PoolWriteDecision::refusal(uid.clone(), true, 8, Some(9)).unwrap();
    assert_eq!(deleting.as_str(), "refused_deleting");
    assert_eq!(deleting.observed_fence(), None);
    assert_eq!(deleting.pool_uid(), Some("original-pool"));
    let stale = PoolWriteDecision::refusal(uid.clone(), false, 8, Some(9)).unwrap();
    assert_eq!(stale.as_str(), "refused_stale_fence");
    assert_eq!(stale.observed_fence(), Some(9));
    assert_eq!(stale.pool_uid(), Some("original-pool"));
    let written = PoolWriteDecision::Written {
        pool_uid: uid.clone(),
    };
    assert_eq!(written.as_str(), "written");
    assert_eq!(written.pool_uid(), Some("original-pool"));
    assert_eq!(written.observed_fence(), None);
    assert_eq!(
        PoolWriteDecision::Unchanged { pool_uid: None }.as_str(),
        "unchanged"
    );
    assert_eq!(
        cma_sandbox_adapter::agent_sandbox::ProviderWrite::PoolPatch.as_str(),
        "pool_patch"
    );
    for fence in [None, Some(7), Some(8)] {
        assert_eq!(
            PoolWriteDecision::refusal(uid.clone(), false, 8, fence),
            None
        );
    }
}
