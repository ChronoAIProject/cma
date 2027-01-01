use crate::hosted_acp_declaration::ready_owners_rule;
use crate::receiver_renewal::{renewal_optional_text, renewal_pod_rule};

verus! {

pub open spec fn retirement_identity_coordinates(identity: RetirementIdentity) -> (Seq<char>, Option<Seq<char>>, Option<i32>) {
    (identity.uid@, renewal_optional_text(identity.container), identity.restart)
}

pub open spec fn retirement_identity_rule(observed: RetirementIdentity, expected: RetirementIdentity, exact: bool) -> bool {
    exact <==> retirement_identity_coordinates(observed) == retirement_identity_coordinates(expected)
}

pub open spec fn native_identity_coordinates(identity: NativeIdentity) -> (u64, Option<Seq<char>>, Option<Seq<char>>) {
    (identity.epoch, renewal_optional_text(identity.sandbox), renewal_optional_text(identity.request_digest))
}

pub open spec fn native_identity_rule(observed: NativeIdentity, expected: NativeIdentity, exact: bool) -> bool {
    exact <==> native_identity_coordinates(observed) == native_identity_coordinates(expected)
}

pub open spec fn selected_receiver_identity_rule(observed: Option<RetirementIdentity>, expected: RetirementIdentity,
    address: RenewalPodIp, host: Option<RenewalPodIp>, exact: bool) -> bool {
    exact <==> (observed is Some && retirement_identity_coordinates(observed->Some_0) == retirement_identity_coordinates(expected)) && host == Some(address)
}

pub open spec fn receiver_snapshot_equal(original: ReceiverSnapshot, fresh: ReceiverSnapshot) -> bool {
    &&& match (original.retirement, fresh.retirement) {
        (Some(left), Some(right)) => left.handle@ == right.handle@ && retirement_identity_coordinates(left.identity) == retirement_identity_coordinates(right.identity),
        (None, None) => true,
        _ => false,
    }
    &&& match (original.identity, fresh.identity) {
        (Some(left), Some(right)) => native_identity_coordinates(left) == native_identity_coordinates(right),
        (None, None) => true,
        _ => false,
    }
    &&& match (original.binding, fresh.binding) {
        (Some(left), Some(right)) => renewal_pod_rule(left, right),
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn receiver_snapshot_rule(original: ReceiverSnapshot, fresh: ReceiverSnapshot, exact: bool) -> bool {
    exact <==> receiver_snapshot_equal(original, fresh)
}

pub open spec fn retry_receiver_rule(original: ReceiverSnapshot, fresh: ReceiverSnapshot, exact: bool) -> bool {
    exact <==> original.retirement is Some && receiver_snapshot_equal(original, fresh)
}

pub open spec fn retry_control_rule(original: &str, fresh: Option<&str>, original_token: Option<&str>, fresh_token: Option<&str>, exact: bool) -> bool {
    exact <==> renewal_optional_text(fresh) == Some(original@) && renewal_optional_text(original_token) == renewal_optional_text(fresh_token)
}


pub open spec fn owner_acknowledgement_rule(protocol: u32, required: u32, echoed: ReadyOwner, retained: ReadyOwner,
    refusal: Option<AcknowledgementRefusal>) -> bool {
    let exact = ready_owners_rule(echoed, retained, true);
    match refusal {
        Some(AcknowledgementRefusal::ProtocolMismatch) => protocol != required,
        Some(AcknowledgementRefusal::AuthorityLost) => protocol == required && !exact,
        None => protocol == required && exact,
    }
}

pub open spec fn current_receiver_owner_rule(current: Option<ReadyOwner>, retained: ReadyOwner, exact: bool) -> bool {
    exact <==> match current {
        Some(owner) => ready_owners_rule(owner, retained, true),
        None => false,
    }
}

pub open spec fn receiver_lease_owner_rule(current: ReadyOwner, retained: ReadyOwner, requested: &str, exact: bool) -> bool {
    exact <==> ready_owners_rule(current, retained, true) && retained.agent_id@ == requested@
}

pub open spec fn native_lease_identity_rule(observation: Option<NativeLeaseObservation>, result: Result<Option<(&str, u64)>, ()>) -> bool {
    match observation {
        None => result == Ok(None),
        Some(native) => {
            let complete = native.sandbox is Some && native.sandbox->Some_0@.len() > 0 && native.generation is Some && native.generation->Some_0 > 0;
            match result {
                Ok(Some((sandbox, generation))) => complete && sandbox@ == native.sandbox->Some_0@ && generation == native.generation->Some_0,
                Err(()) => !complete,
                _ => false,
            }
        },
    }
}


pub open spec fn held_receiver_cache_gate_rule(prerequisite: bool, observed: Option<bool>, admitted: bool) -> bool {
    admitted <==> prerequisite && observed == Some(true)
}

}
