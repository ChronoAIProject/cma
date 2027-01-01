use cma_sandbox_adapter::hosted_attachment_order_policy::*;

#[test]
fn issuance_and_receipt_fences() {
    use AttachmentDomain::*;
    assert_eq!(Agent.other(), Sandbox);
    assert_eq!(Sandbox.other(), Agent);
    assert_eq!(
        attachment_issuance(3, 4, false, 8, 128),
        IssuanceRoute::Allow
    );
    assert_eq!(
        attachment_issuance(8, 4, false, 8, 127),
        IssuanceRoute::Refuse
    );
    assert_eq!(
        attachment_issuance(9, 4, false, 8, 128),
        IssuanceRoute::ObserveEviction
    );
    assert!(attachment_order_before((2, 9), (3, 1)));
    assert!(!attachment_order_before((2, 9), (2, 9)));
    assert!(attachment_order_advances((3, 1), (2, 9), 7, 7));
    assert!(!attachment_order_advances((3, 1), (2, 9), 6, 7));
    assert_eq!(attachment_renewal(9, 7), (true, 9));
    assert_eq!(attachment_renewal(6, 7), (false, 7));
    let row = SettledObservation {
        boot: "boot",
        operation: "operation",
        origin: 4,
        sequence: 9,
        latest: (4, 9),
    };
    let wrong = SettledObservation {
        operation: "other",
        ..row
    };
    let future = SettledObservation {
        latest: (4, 8),
        ..row
    };
    assert!(attachment_is_settled(
        &[future, wrong, row],
        "boot",
        "operation"
    ));
    assert!(!attachment_is_settled(
        &[future, wrong],
        "boot",
        "operation"
    ));
    assert_eq!(attachment_open_domain(true, true), Some(Sandbox));
    assert_eq!(attachment_open_domain(false, true), Some(Agent));
    assert!(attachment_proof_needed(Some(Agent), Sandbox, false, None));
    assert!(attachment_proof_needed(None, Sandbox, true, None));
    assert!(attachment_proof_needed(
        Some(Sandbox),
        Sandbox,
        false,
        Some(None)
    ));
    assert!(!attachment_proof_needed(
        Some(Sandbox),
        Sandbox,
        true,
        Some(Some(Sandbox))
    ));
    assert_eq!(attachment_new_issue(3, 4, 128), NewIssue::Stale);
    assert_eq!(attachment_new_issue(4, 4, 128), NewIssue::EvictThenInsert);
    assert_eq!(attachment_new_issue(4, 4, 127), NewIssue::Insert);
    assert!(attachment_forgotten(0, 7));
    assert!(attachment_forgotten(7, 0));
    assert!(!attachment_forgotten(0, 0));
    assert!(attachment_confirmation_allowed(7, 7));
    assert!(!attachment_confirmation_allowed(7, 6));
    assert!(attachment_invalidation_cleared(Some(7)));
    assert!(!attachment_invalidation_cleared(None));
}

#[test]
fn eviction_uses_complete_history_and_first_minimum() {
    use AttachmentDomain::*;
    let old = EvictionObservation {
        domain: Agent,
        origin: 3,
        sequence: 5,
        accepted: None,
        pending: false,
        latest: (1, 2),
        active: 0,
        invalidates_link: false,
    };
    let active = EvictionObservation {
        origin: 1,
        active: 1,
        ..old
    };
    let accepted = EvictionObservation {
        origin: 1,
        accepted: Some((1, 5)),
        ..old
    };
    let pending = EvictionObservation {
        origin: 1,
        pending: true,
        latest: (1, 5),
        ..old
    };
    let invalidates = EvictionObservation {
        origin: 1,
        invalidates_link: true,
        ..old
    };
    let other_domain = EvictionObservation {
        domain: Sandbox,
        origin: 1,
        ..old
    };
    let best = EvictionObservation { origin: 2, ..old };
    for refused in [active, accepted, pending, invalidates] {
        assert!(!attachment_eviction_eligible(refused, Agent, 9));
    }
    assert!(attachment_eviction_eligible(best, Agent, 9));
    assert!(attachment_eviction_before(best, other_domain, Agent));
    assert_eq!(
        attachment_eviction_candidate(
            &[
                active,
                accepted,
                pending,
                invalidates,
                other_domain,
                old,
                best,
                best
            ],
            Agent,
            9
        ),
        Some(6)
    );
    assert_eq!(
        attachment_eviction_candidate(&[active, accepted, pending, invalidates], Agent, 9),
        None
    );
}

#[test]
fn actual_history_refuses_live_eviction_and_confirms_only_the_original_stream() {
    use cma_runtime_wire::{runtime::RuntimeHandle, AgentSlot, ConversationId};
    use cma_sandbox_adapter::{
        hosted_attachment_order::{AttachmentOperation, AttachmentOrder, AttachmentReceipt},
        hosted_control_values::HostedAttachmentIdentity,
    };
    use std::sync::{Arc, OnceLock};
    let mut history = AttachmentOrder::default();
    let operation = |origin, id: String| AttachmentOperation {
        domain: AttachmentDomain::Agent,
        origin,
        boot: "boot".into(),
        operation: id,
    };
    let mut active = Vec::new();
    for n in 1..=128 {
        let key = operation(n, format!("op-{n}"));
        assert!(history.can_issue(&key));
        active.push(history.issue(key, n).unwrap().1);
    }
    let next = operation(129, "next".into());
    assert!(!history.can_issue(&next));
    drop(active.remove(0));
    assert!(history.can_issue(&next));
    assert!(history.issue(next.clone(), 129).is_some());
    assert!(history.has_forgotten_operations());
    assert!(!history.can_issue(&operation(1, "new".into())));
    assert!(history.advance(&next, (129, 129), 7));
    assert!(!history.advance(&next, (129, 129), 8));
    let identity = HostedAttachmentIdentity {
        runtime: RuntimeHandle::new("runtime"),
        slot: AgentSlot::new("agent"),
        authority_fence: 7,
        boot_id: "boot".into(),
        rt_op_id: "next".into(),
        conversation_id: ConversationId::new("session"),
        stream_id: None,
    };
    assert!(history.settled(&identity));
    let stream = Arc::new(OnceLock::new());
    history.remember_pending(
        AttachmentDomain::Agent,
        AttachmentReceipt {
            identity: identity.clone(),
            stream: stream.clone(),
        },
    );
    let wrong = AttachmentReceipt {
        identity: identity.clone(),
        stream: Arc::new(OnceLock::new()),
    };
    assert!(history.confirm(&wrong).is_none());
    let mut old = identity.clone();
    old.authority_fence = 6;
    let stale = AttachmentReceipt {
        identity: old,
        stream: stream.clone(),
    };
    assert!(history.confirm(&stale).is_none());
    let proof = AttachmentReceipt { identity, stream };
    assert!(history.confirm(&proof).is_some());
}
