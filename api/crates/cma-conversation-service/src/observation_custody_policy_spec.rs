use vstd::string::StringSliceAdditionalSpecFns;

use crate::file_write::same_fragment;

use crate::ownership::exact_owner_rule;

verus! {

pub open spec fn observation_single_proof_rule(count: usize, single: bool) -> bool {
    single <==> count == 1
}

pub open spec fn observation_peer_owner_rule(
    selected: OwnerStamp<'_>, peer: OwnerStamp<'_>, instance: &str, current: bool,
) -> bool {
    current <==> selected.1@ == instance@ && exact_owner_rule(selected, Some(peer), true)
}

pub open spec fn observation_lookup_rule<T, Timeout>(
    observed: &Result<Result<T, ObservationLookupError>, Timeout>,
    snapshot: bool,
    outcome: &ObservationLookup<T>,
) -> bool {
    match outcome {
        ObservationLookup::Destination(retained) =>
            observed matches Ok(Ok(original)) && retained == original,
        ObservationLookup::Durable => snapshot && !(observed matches Ok(Ok(_))),
        ObservationLookup::MemberUnavailable =>
            !snapshot && observed matches Ok(Err(ObservationLookupError::MemberUnavailable)),
        ObservationLookup::Unavailable =>
            !snapshot && observed matches Ok(Err(ObservationLookupError::Dependency)),
        ObservationLookup::Deadline => !snapshot && observed is Err,
    }
}

pub open spec fn observation_peer_problem_rule(status: u16, content_type: Option<&[u8]>, check: bool) -> bool {
    check <==> status == 503 && match content_type {
        Some(kind) => kind@.len() == "application/problem+json".spec_bytes().len()
            && same_fragment(kind@, "application/problem+json".spec_bytes(), 0),
        None => false,
    }
}

pub open spec fn observation_durable_problem_rule(code: Option<&str>, fallback: bool) -> bool {
    fallback <==> (code matches Some(value) && value@ == "agent_owner_unavailable"@)
}

pub open spec fn observation_capacity_rule<T, Error>(
    reservation: &Result<T, Error>, control_fallback: bool, outcome: &ObservationCapacity<T>,
) -> bool {
    match outcome {
        ObservationCapacity::Reserved(held) => reservation matches Ok(original) && held == original,
        ObservationCapacity::Durable => control_fallback && reservation is Err,
        ObservationCapacity::Refuse => !control_fallback && reservation is Err,
    }
}

pub open spec fn observation_remote_fallback_rule(snapshot: bool, control: bool, fallback: ObservationFallback) -> bool {
    match fallback {
        ObservationFallback::Snapshot => snapshot,
        ObservationFallback::Control => !snapshot && control,
        ObservationFallback::None => !snapshot && !control,
    }
}

pub open spec fn observation_read_source_rule<T>(peer: &Option<T>, read: ObservationRead) -> bool {
    match read {
        ObservationRead::Peer => peer is Some,
        ObservationRead::Public => peer is None,
    }
}

pub open spec fn observation_delivery_rule(
    owner: &str, instance: &str, source: ObservationRead, delivery: ObservationDelivery,
) -> bool {
    match delivery {
        ObservationDelivery::Local => owner@ == instance@,
        ObservationDelivery::RefusePeer => owner@ != instance@ && source is Peer,
        ObservationDelivery::Forward => owner@ != instance@ && source is Public,
    }
}

pub open spec fn observation_owner_envelope_rule(requested: Option<bool>, envelope: bool) -> bool {
    envelope <==> requested == Some(true)
}


#[verifier::prophetic]
pub open spec fn observation_control_fallback_rule<A: FnOnce() -> bool>(
    peer_proof: bool, approve: A, fallback: bool,
) -> bool {
    if peer_proof {
        !fallback
    } else {
        approve.ensures((), fallback)
    }
}

#[verifier::prophetic]
pub open spec fn observation_check_personal<F: FnOnce() -> bool>(
    source: ObservationRead, read_finite: F,
) -> bool {
    source is Public && read_finite.ensures((), false)
}

#[verifier::prophetic]
pub open spec fn observation_public_replay_rule<F: FnOnce() -> bool, P: FnOnce() -> bool>(
    source: ObservationRead, read_finite: F, read_personal: P, replay: ObservationPublicReplay,
) -> bool {
    match replay {
        ObservationPublicReplay::Finite => source is Public && read_finite.ensures((), true),
        ObservationPublicReplay::PersonalSubmit =>
            observation_check_personal(source, read_finite) && read_personal.ensures((), true),
        ObservationPublicReplay::Observe => source is Peer
            || (observation_check_personal(source, read_finite) && read_personal.ensures((), false)),
    }
}


#[verifier::prophetic]
pub open spec fn observation_approval_one_answer<R: FnOnce() -> bool>(
    peer_proof: bool, approve: R,
) -> bool {
    !peer_proof ==> observation_custody_answers_once(approve)
}

#[verifier::prophetic]
pub open spec fn observation_public_reads_one_answer<F: FnOnce() -> bool, P: FnOnce() -> bool>(
    source: ObservationRead, finite: F, personal: P,
) -> bool {
    &&& (source is Public ==> observation_custody_answers_once(finite))
    &&& (observation_check_personal(source, finite) ==> observation_custody_answers_once(personal))
}

#[verifier::prophetic]
pub open spec fn observation_custody_answers_once<R: FnOnce() -> bool>(read: R) -> bool {
    &&& read.requires(())
    &&& read.ensures((), true) != read.ensures((), false)
}
}
