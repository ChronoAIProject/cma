use cma_operation_runner::fenced_timeout::turn_binding_authority::*;
use cma_sandbox_domain::command_parent::{BindingAdmission, BindingCommandIdentity};
use vstd::prelude::*;

verus! {

pub fn check_turn_binding_ancestry() {
    proof! {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@[0] != "b"@[0]);
    }
    let parent = BindingCoordinates {
        binding: "a", generation: 3, owner: "a", sandbox: "a", workspace: "a",
    };
    let provider = 1u64;
    let conversation = 2u64;
    let other = 3u64;
    let same = |left: &u64, right: &u64| -> (equal: bool)
        ensures equal == (*left == *right)
    { *left == *right };
    proof! {
        assert(same.requires((&provider, &provider)));
        assert(same.ensures((&provider, &provider), true));
        assert(!same.ensures((&provider, &provider), false));
        assert(same.requires((&conversation, &conversation)));
        assert(same.ensures((&conversation, &conversation), true));
        assert(!same.ensures((&conversation, &conversation), false));
        assert(same.requires((&conversation, &other)));
        assert(!same.ensures((&conversation, &other), true));
        assert(same.ensures((&conversation, &other), false));
    }
    let live = turn_binding_ancestry(BindingAncestry {
        provider: (&provider, &provider), conversation: (&conversation, &conversation),
        phase: BindingPhase::Ready, delivering_credential: false, conversation_ready: true,
        parent, child: parent,
    }, same, same);
    let delivery = turn_binding_ancestry(BindingAncestry {
        provider: (&provider, &provider), conversation: (&conversation, &conversation),
        phase: BindingPhase::Provisioning, delivering_credential: true, conversation_ready: true,
        parent, child: parent,
    }, same, same);
    let provisioning = turn_binding_ancestry(BindingAncestry {
        provider: (&provider, &provider), conversation: (&conversation, &conversation),
        phase: BindingPhase::Provisioning, delivering_credential: false, conversation_ready: true,
        parent, child: parent,
    }, same, same);
    let retired = turn_binding_ancestry(BindingAncestry {
        provider: (&provider, &provider), conversation: (&conversation, &conversation),
        phase: BindingPhase::Retired, delivering_credential: true, conversation_ready: true,
        parent, child: parent,
    }, same, same);
    let failed = turn_binding_ancestry(BindingAncestry {
        provider: (&provider, &provider), conversation: (&conversation, &conversation),
        phase: BindingPhase::Failed, delivering_credential: true, conversation_ready: true,
        parent, child: parent,
    }, same, same);
    let unready = turn_binding_ancestry(BindingAncestry {
        provider: (&provider, &provider), conversation: (&conversation, &conversation),
        phase: BindingPhase::Ready, delivering_credential: false, conversation_ready: false,
        parent, child: parent,
    }, same, same);
    let foreign = turn_binding_ancestry(BindingAncestry {
        provider: (&provider, &provider), conversation: (&conversation, &conversation),
        phase: BindingPhase::Ready, delivering_credential: false, conversation_ready: true,
        parent, child: BindingCoordinates { owner: "b", ..parent },
    }, same, same);
    let changed = turn_binding_ancestry(BindingAncestry {
        provider: (&provider, &provider), conversation: (&conversation, &other), phase: BindingPhase::Ready,
        delivering_credential: false, conversation_ready: true, parent, child: parent,
    }, same, same);
    let ghost exact = live && delivery && !provisioning && !retired && !failed && !unready && !foreign && !changed;
    assert(exact); // checks turn_binding_ancestry_result with turn_binding_authority_client::check_turn_binding_ancestry in fenced_timeout::turn_binding_authority::stored_binding_compares_both_records_and_all_coordinates
}

pub fn check_turn_binding_check() {
    let provider = turn_binding_check::<u8>(BindingCheck::Provider(Ok(())));
    let conversation = turn_binding_check::<u8>(BindingCheck::Conversation(Ok(())));
    let corrupt_parent = turn_binding_check(BindingCheck::Provider(Err(5u8)));
    let corrupt_child = turn_binding_check(BindingCheck::Conversation(Err(6u8)));
    let stale = turn_binding_check::<u8>(BindingCheck::Current(false));
    let current = turn_binding_check::<u8>(BindingCheck::Current(true));
    let expected = BindingAdmission {
        provider_conversation: "c", binding_authority: "binding:a", generation: 3,
        agent_id: "a", subject: "owner",
    };
    let observed = BindingCommandIdentity {
        provider_conversation: Some("c"), authority_id: "binding:a", grant_revision: Some(3),
        policy_revision: 1, has_replay_principal: false, agent_id: "a",
        api_actor_without_delegation: Some("owner"), api_source: true,
    };
    let valid = turn_binding_check::<u8>(BindingCheck::Command(expected, observed, true));
    let invalid = turn_binding_check::<u8>(BindingCheck::Command(expected, observed, false));
    let ghost shape = provider is CheckConversation && conversation is CompareRecords
        && corrupt_parent == BindingDecision::Corrupt(5u8) && corrupt_child == BindingDecision::Corrupt(6u8);
    let ghost exact = shape && stale is Conflict && current is Current
        && valid is Accepted && invalid is Invalid;
    assert(exact); // checks turn_binding_check_result with turn_binding_authority_client::check_turn_binding_check in fenced_timeout::turn_binding_authority::binding_validation_keeps_the_first_error_and_command_refusal
}

pub fn check_turn_binding_source() {
    let binding = [b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let other = [b'b', b'i', b'n', b'd', b'i', b'n', b'g'];
    let proof = turn_binding_source(BindingSource::Reservation {
        proof: true, authority: &binding, external_event: true,
    });
    let bare = turn_binding_source(BindingSource::Reservation {
        proof: false, authority: &binding, external_event: false,
    });
    let event = turn_binding_source(BindingSource::Reservation {
        proof: false, authority: &other, external_event: true,
    });
    let ordinary = turn_binding_source(BindingSource::Reservation {
        proof: false, authority: &other, external_event: false,
    });
    let lookup = turn_binding_source(BindingSource::Retry(&binding));
    let missing = turn_binding_source(BindingSource::Retry(&other));
    proof! {
        assert(binding@ == seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':']);
        assert(other@.len() == 7);
        assert(binding@.is_prefix_of(binding@));
        assert(!binding@.is_prefix_of(other@));
    }
    let ghost exact = proof is CheckProof && bare is Invalid && event is Invalid
        && ordinary is Unbound && lookup == BindingRoute::ReadBinding(8) && missing is NoRetry;
    assert(exact); // checks turn_binding_source_result with turn_binding_authority_client::check_turn_binding_source in fenced_timeout::turn_binding_authority::binding_prefix_and_external_event_require_proof
}

pub fn check_turn_binding_first() {
    proof! {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@[0] != "b"@[0]);
    }
    let request = BindingSlot { binding: "a", generation: 3, agent: "a" };
    let foreign = BindingSlot { binding: "b", ..request };
    let stale = BindingSlot { generation: 2, ..request };
    let other = BindingSlot { agent: "b", ..request };
    let rows = [foreign, stale, other, request, request];
    let found = turn_binding_first(request, &rows);
    let missing = turn_binding_first(request, &[foreign, stale, other]);
    let empty = turn_binding_first(request, &[]);
    proof! {
        assert(rows@.len() == 5 && rows@[3] == request && rows@[4] == request);
        assert(rows@[0].binding@ != request.binding@ && rows@[1].generation != request.generation);
        assert(rows@[2].agent@ != request.agent@);
        if found is Some {
            let index = found.unwrap();
            assert(index >= 3);
            assert(index <= 3);
        }
    }
    let tail = turn_binding_first(request, &[foreign, request]);
    assert(found == Some(3) && tail == Some(1) && missing is None && empty is None); // checks turn_binding_first_result with turn_binding_authority_client::check_turn_binding_first in fenced_timeout::turn_binding_authority::retry_uses_the_first_exact_stored_generation_and_agent
}

pub fn check_turn_binding_read() {
    let parent = turn_binding_read::<u64, u8>(BindingRead::Provider(Ok(Some(3))));
    let child = turn_binding_read::<u64, u8>(BindingRead::Conversation(Ok(Some(5))));
    let absent = turn_binding_read::<u64, u8>(BindingRead::Provider(Ok(None)));
    let missing = turn_binding_read::<u64, u8>(BindingRead::Conversation(Ok(None)));
    let parent_error = turn_binding_read::<u64, u8>(BindingRead::Provider(Err(7)));
    let child_error = turn_binding_read::<u64, u8>(BindingRead::Conversation(Err(9)));
    let allowed = turn_binding_read::<u64, u8>(BindingRead::Proof(11, Ok(())));
    let refused = turn_binding_read::<u64, u8>(BindingRead::Proof(11, Err(13)));
    let ghost exact = parent == BindingReadStep::ReadConversation(3u64)
        && child == BindingReadStep::CheckCommand(5u64) && absent is NoRetry && missing is NoRetry
        && parent_error == BindingReadStep::Error(7u8) && child_error == BindingReadStep::Error(9u8)
        && allowed == BindingReadStep::Retry(11u64) && refused is NoRetry;
    assert(exact); // checks turn_binding_read_result with turn_binding_authority_client::check_turn_binding_read in fenced_timeout::turn_binding_authority::missing_or_refused_binding_never_authorizes_a_retry
}

pub fn check_turn_binding_fence() {
    let none = turn_binding_fence(BindingFence::Proof { supplied: false });
    let lock = turn_binding_fence(BindingFence::Proof { supplied: true });
    let parent = turn_binding_fence(BindingFence::ParentWrite(1));
    let lost = turn_binding_fence(BindingFence::ParentWrite(0));
    let duplicate = turn_binding_fence(BindingFence::ParentWrite(2));
    let provider = turn_binding_fence(BindingFence::Provider { found: true });
    let missing = turn_binding_fence(BindingFence::Provider { found: false });
    let conversation = turn_binding_fence(BindingFence::Conversation { found: true });
    let expired = turn_binding_fence(BindingFence::Conversation { found: false });
    let fresh = turn_binding_fence(BindingFence::Input {
        continuation: false, proof: true, external_event: true,
    });
    let continued = turn_binding_fence(BindingFence::Input {
        continuation: true, proof: true, external_event: true,
    });
    let ghost exact = none is Skip && lock is Lock && parent is ReadProvider
        && lost is Conflict && duplicate is Conflict && provider is ReadConversation
        && missing is Conflict && conversation is Validate && expired is Conflict
        && fresh is CheckReset && continued is Skip;
    assert(exact); // checks turn_binding_fence_result with turn_binding_authority_client::check_turn_binding_fence in fenced_timeout::turn_binding_authority::binding_fence_precedes_both_reads_and_reset_check
}

pub fn check_turn_binding_reconcile() {
    let ordinary = turn_binding_reconcile(DeferredBinding::Observe {
        deferred: false, ownership: true, owner: false,
    });
    let stale = turn_binding_reconcile(DeferredBinding::Observe {
        deferred: true, ownership: true, owner: false,
    });
    let local = turn_binding_reconcile(DeferredBinding::Observe {
        deferred: true, ownership: false, owner: false,
    });
    let owned = turn_binding_reconcile(DeferredBinding::Observe {
        deferred: true, ownership: true, owner: true,
    });
    let proof = turn_binding_reconcile(DeferredBinding::Proof { present: true });
    let absent = turn_binding_reconcile(DeferredBinding::Proof { present: false });
    let corrupt = turn_binding_reconcile(DeferredBinding::ReadFailure { corrupt: true });
    let driver = turn_binding_reconcile(DeferredBinding::ReadFailure { corrupt: false });
    let parent = turn_binding_reconcile(DeferredBinding::ParentFence { matched: true });
    let lost = turn_binding_reconcile(DeferredBinding::ParentFence { matched: false });
    let agent = turn_binding_reconcile(DeferredBinding::AgentFence(1));
    let unmatched = turn_binding_reconcile(DeferredBinding::AgentFence(0));
    let ghost exact = ordinary is Skip && stale is StaleClaim && local is ReadProof && owned is ReadProof
        && proof is Retry && absent is Revoked && corrupt is ParkCorrupt && driver is ReturnError
        && parent is FenceOwner && lost is Conflict && agent is Publish && unmatched is Conflict;
    assert(exact); // checks turn_binding_reconcile_result with turn_binding_authority_client::check_turn_binding_reconcile in fenced_timeout::turn_binding_authority::deferred_retry_requires_owner_proof_and_both_write_fences
}

pub fn check_turn_binding_context() {
    let absent = turn_binding_context(None, None);
    let original = turn_binding_context(Some(("event", None)), Some(("actor", None)));
    let provider = turn_binding_context(Some(("event", Some("provider"))), Some(("actor", Some("delegation"))));
    let delegated = turn_binding_context(None, Some(("actor", Some("delegation"))));
    let ghost exact = absent == (None, None) && original == (Some("event"), Some("actor"))
        && provider == (Some("provider"), None) && delegated == (None, None);
    assert(exact); // checks turn_binding_context_result with turn_binding_authority_client::check_turn_binding_context in fenced_timeout::turn_binding_authority::binding_context_preserves_provider_override_and_undelegated_actor
}

} // verus!
