use cma_operation_runner::fenced_timeout::turn_binding_authority::*;
use cma_sandbox_domain::command_parent::{BindingAdmission, BindingCommandIdentity};

#[test]
fn stored_binding_compares_both_records_and_all_coordinates() {
    use std::cell::RefCell;
    let parent = BindingCoordinates {
        binding: "b", generation: 3, owner: "o", sandbox: "s", workspace: "w",
    };
    let compare = |records: (u64, u64), rows: (u32, u32),
                   phase, credential, ready, child| {
        let calls = RefCell::new(Vec::new());
        let result = turn_binding_ancestry(
            BindingAncestry {
                provider: (&records.0, &records.1),
                conversation: (&rows.0, &rows.1),
                phase, delivering_credential: credential, conversation_ready: ready, parent, child,
            },
            |left, right| {
                calls.borrow_mut().push("provider");
                left == right
            },
            |left, right| {
                calls.borrow_mut().push("conversation");
                left == right
            },
        );
        (result, calls.into_inner())
    };
    for (phase, credential, ready, expected) in [
        (BindingPhase::Ready, false, true, true),
        (BindingPhase::Provisioning, true, true, true),
        (BindingPhase::Provisioning, false, true, false),
        (BindingPhase::Ready, false, false, false),
        (BindingPhase::Failed, true, true, false),
        (BindingPhase::Retired, true, true, false),
    ] {
        assert_eq!(compare((1, 1), (2, 2), phase, credential, ready, parent),
            (expected, vec!["provider", "conversation"]));
    }
    assert_eq!(
        compare((1, 3), (2, 2), BindingPhase::Ready, false, true, parent),
        (false, vec!["provider"]),
    );
    assert_eq!(
        compare((1, 1), (2, 3), BindingPhase::Ready, false, true, parent),
        (false, vec!["provider", "conversation"]),
    );
    for child in [
        BindingCoordinates { binding: "other", ..parent },
        BindingCoordinates { generation: 4, ..parent },
        BindingCoordinates { owner: "other", ..parent },
        BindingCoordinates { sandbox: "other", ..parent },
        BindingCoordinates { workspace: "other", ..parent },
    ] {
        assert!(!compare((1, 1), (2, 2), BindingPhase::Ready, false, true, child).0);
    }
}

#[test]
fn binding_validation_keeps_the_first_error_and_command_refusal() {
    use BindingCheck::*;
    use BindingDecision as Decision;
    assert_eq!(turn_binding_check::<u8>(Provider(Ok(()))), Decision::CheckConversation);
    assert_eq!(turn_binding_check::<u8>(Conversation(Ok(()))), Decision::CompareRecords);
    assert_eq!(turn_binding_check(Provider(Err(5))), Decision::Corrupt(5));
    assert_eq!(turn_binding_check(Conversation(Err(6))), Decision::Corrupt(6));
    assert_eq!(turn_binding_check::<u8>(Current(false)), Decision::Conflict);
    assert_eq!(turn_binding_check::<u8>(Current(true)), Decision::Current);
    let expected = BindingAdmission {
        provider_conversation: "c", binding_authority: "binding:a", generation: 3,
        agent_id: "a", subject: "owner",
    };
    let observed = BindingCommandIdentity {
        provider_conversation: Some("c"), authority_id: "binding:a", grant_revision: Some(3),
        policy_revision: 1, has_replay_principal: false, agent_id: "a",
        api_actor_without_delegation: Some("owner"), api_source: true,
    };
    let check = |observed, owner| turn_binding_check::<u8>(Command(expected, observed, owner));
    assert_eq!(check(observed, true), Decision::Accepted);
    assert_eq!(check(BindingCommandIdentity { provider_conversation: None, ..observed }, true), Decision::Accepted);
    assert_eq!(check(observed, false), Decision::Invalid);
    for invalid in [
        BindingCommandIdentity { provider_conversation: Some("other"), ..observed },
        BindingCommandIdentity { grant_revision: Some(4), ..observed },
        BindingCommandIdentity { api_actor_without_delegation: None, ..observed },
    ] {
        assert_eq!(check(invalid, true), Decision::Invalid);
    }
}

#[test]
fn binding_prefix_and_external_event_require_proof() {
    use BindingRoute::*;
    for (provided, authority, external, route) in [
        (true, "binding:old", true, CheckProof),
        (true, "other", false, CheckProof),
        (false, "binding:", false, Invalid),
        (false, "other", true, Invalid),
        (false, "binding", false, Unbound),
        (false, "", false, Unbound),
    ] {
        assert_eq!(turn_binding_source(BindingSource::Reservation {
            proof: provided, authority: authority.as_bytes(), external_event: external,
        }), route);
    }
    for text in ["binding:", "binding:with-suffix", "binding:é"] {
        let ReadBinding(offset) = turn_binding_source(BindingSource::Retry(text.as_bytes())) else {
            panic!("expected original binding suffix");
        };
        assert_eq!(&text[offset..], text.strip_prefix("binding:").unwrap());
    }
    assert_eq!(turn_binding_source(BindingSource::Retry(b"xbinding:a")), NoRetry);
    assert_eq!(turn_binding_source(BindingSource::Retry(b"Binding:a")), NoRetry);
}

#[test]
fn retry_uses_the_first_exact_stored_generation_and_agent() {
    let requested = BindingSlot { binding: "a", generation: 3, agent: "a" };
    let foreign = BindingSlot { binding: "b", ..requested };
    let stale = BindingSlot { generation: 2, ..requested };
    let other = BindingSlot { agent: "b", ..requested };
    assert_eq!(turn_binding_first(requested, &[foreign, stale, other, requested, requested]), Some(3));
    assert_eq!(turn_binding_first(requested, &[requested, stale, requested]), Some(0));
    assert_eq!(turn_binding_first(requested, &[foreign, stale, other]), None);
    assert_eq!(turn_binding_first(requested, &[]), None);
}

#[test]
fn missing_or_refused_binding_never_authorizes_a_retry() {
    use BindingRead::*;
    use BindingReadStep::*;
    let route = turn_binding_read::<u64, u8>;
    assert_eq!(route(Provider(Ok(Some(3)))), ReadConversation(3));
    assert_eq!(route(Conversation(Ok(Some(5)))), CheckCommand(5));
    assert_eq!(route(Provider(Ok(None))), NoRetry);
    assert_eq!(route(Conversation(Ok(None))), NoRetry);
    assert_eq!(route(Provider(Err(7))), Error(7));
    assert_eq!(route(Conversation(Err(9))), Error(9));
    assert_eq!(route(Proof(11, Ok(()))), Retry(11));
    assert_eq!(route(Proof(11, Err(13))), NoRetry);
}

#[test]
fn binding_fence_precedes_both_reads_and_reset_check() {
    use BindingFence::*;
    use BindingFenceStep::*;
    for (facts, expected) in [
        (Proof { supplied: false }, Skip),
        (Proof { supplied: true }, Lock),
        (ParentWrite(0), Conflict),
        (ParentWrite(1), ReadProvider),
        (ParentWrite(2), Conflict),
        (Provider { found: true }, ReadConversation),
        (Provider { found: false }, Conflict),
        (Conversation { found: true }, Validate),
        (Conversation { found: false }, Conflict),
    ] {
        assert_eq!(turn_binding_fence(facts), expected);
    }
    for continuation in [false, true] {
        for proof in [false, true] {
            for external_event in [false, true] {
                let expected = if !continuation && proof && external_event { CheckReset } else { Skip };
                assert_eq!(turn_binding_fence(Input { continuation, proof, external_event }), expected);
            }
        }
    }
}

#[test]
fn deferred_retry_requires_owner_proof_and_both_write_fences() {
    use DeferredBinding::*;
    use DeferredBindingStep::*;
    for (facts, expected) in [
        (Observe { deferred: false, ownership: true, owner: false }, Skip),
        (Observe { deferred: true, ownership: true, owner: false }, StaleClaim),
        (Observe { deferred: true, ownership: true, owner: true }, ReadProof),
        (Observe { deferred: true, ownership: false, owner: false }, ReadProof),
        (Proof { present: true }, Retry),
        (Proof { present: false }, Revoked),
        (ReadFailure { corrupt: true }, ParkCorrupt),
        (ReadFailure { corrupt: false }, ReturnError),
        (ParentFence { matched: true }, FenceOwner),
        (ParentFence { matched: false }, Conflict),
        (AgentFence(0), Conflict),
        (AgentFence(1), Publish),
        (AgentFence(2), Conflict),
    ] {
        assert_eq!(turn_binding_reconcile(facts), expected);
    }
}

#[test]
fn binding_context_preserves_provider_override_and_undelegated_actor() {
    assert_eq!(turn_binding_context(None, None), (None, None));
    assert_eq!(
        turn_binding_context(Some(("event", None)), Some(("actor", None))),
        (Some("event"), Some("actor")),
    );
    assert_eq!(
        turn_binding_context(Some(("event", Some("provider"))), Some(("actor", Some("delegate")))),
        (Some("provider"), None),
    );
    assert_eq!(
        turn_binding_context(Some(("event", Some(""))), Some(("actor", Some("")))),
        (Some(""), None),
    );
    assert_eq!(turn_binding_context(None, Some(("actor", None))), (None, Some("actor")));
}
