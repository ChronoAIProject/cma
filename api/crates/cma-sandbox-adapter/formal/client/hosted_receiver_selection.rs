use cma_sandbox_adapter::hosted_provider_receiver_selection_policy::*;
use cma_sandbox_adapter::hosted_acp_declaration::ReadyOwner;
use cma_sandbox_adapter::receiver_renewal::RenewalPodIp;
use vstd::prelude::*;

verus! {

pub fn retirement_identity(observed: RetirementIdentity<'_>, expected: RetirementIdentity<'_>) {
    let actual = retirement_identity_matches(observed, expected);
    let original = RetirementIdentity { uid: "u", container: Some("c"), restart: Some(0) };
    let exact = retirement_identity_matches(original, original);
    let changed = retirement_identity_matches(RetirementIdentity { restart: Some(1), ..original }, original);
    let missing = retirement_identity_matches(RetirementIdentity { container: None, ..original }, original);
    assert(actual == (retirement_identity_coordinates(observed) == retirement_identity_coordinates(expected)) && exact && !changed && !missing); // checks retirement_identity_rule with hosted_receiver_selection::retirement_identity in hosted_receiver_selection::receiver_identity_preserves_all_coordinates
}

pub fn native_identity(observed: NativeIdentity<'_>, expected: NativeIdentity<'_>) {
    let actual = native_identity_matches(observed, expected);
    let original = NativeIdentity { epoch: 3, sandbox: Some("s"), request_digest: Some("d") };
    let exact = native_identity_matches(original, original);
    let changed = native_identity_matches(NativeIdentity { epoch: 4, ..original }, original);
    let absent = native_identity_matches(NativeIdentity { request_digest: None, ..original }, original);
    assert(actual == (native_identity_coordinates(observed) == native_identity_coordinates(expected)) && exact && !changed && !absent); // checks native_identity_rule with hosted_receiver_selection::native_identity in hosted_receiver_selection::receiver_identity_preserves_all_coordinates
}

pub fn selected_receiver(observed: Option<RetirementIdentity<'_>>, expected: RetirementIdentity<'_>, address: RenewalPodIp, host: Option<RenewalPodIp>) {
    let actual = selected_receiver_matches(observed, expected, address, host);
    let identity = RetirementIdentity { uid: "u", container: Some("c"), restart: Some(0) };
    let exact = selected_receiver_matches(Some(identity), identity, RenewalPodIp::V4(7), Some(RenewalPodIp::V4(7)));
    let different_address = selected_receiver_matches(Some(identity), identity, RenewalPodIp::V4(7), Some(RenewalPodIp::V4(8)));
    let different_family = selected_receiver_matches(Some(identity), identity, RenewalPodIp::V4(7), Some(RenewalPodIp::V6(7)));
    let missing = selected_receiver_matches(None, identity, RenewalPodIp::V4(7), Some(RenewalPodIp::V4(7)));
    assert(actual == ((observed matches Some(value) && retirement_identity_coordinates(value) == retirement_identity_coordinates(expected)) && host == Some(address)) && exact && !different_address && !different_family && !missing); // checks selected_receiver_identity_rule with hosted_receiver_selection::selected_receiver in hosted_receiver_selection::selected_receiver_requires_exact_pod_and_ip_family
}

pub fn snapshot(original: ReceiverSnapshot<'_>, fresh: ReceiverSnapshot<'_>) {
    let actual = receiver_snapshot_matches(original, fresh);
    let identity = NativeIdentity { epoch: 3, sandbox: Some("s"), request_digest: Some("d") };
    let target = RetirementTarget { handle: "r", identity: RetirementIdentity { uid: "u", container: Some("c"), restart: Some(0) } };
    let retained = ReceiverSnapshot { retirement: Some(target), identity: Some(identity), binding: None };
    let unbound = ReceiverSnapshot { retirement: None, identity: None, binding: None };
    let exact = receiver_snapshot_matches(retained, retained);
    let same_unbound = receiver_snapshot_matches(unbound, unbound);
    let dropped = receiver_snapshot_matches(retained, ReceiverSnapshot { identity: None, ..retained });
    let changed = receiver_snapshot_matches(retained, ReceiverSnapshot { retirement: Some(RetirementTarget { identity: RetirementIdentity { restart: Some(1), ..target.identity }, ..target }), ..retained });
    assert(actual == receiver_snapshot_equal(original, fresh) && exact && same_unbound && !dropped && !changed); // checks receiver_snapshot_rule with hosted_receiver_selection::snapshot in hosted_receiver_selection::retry_snapshot_requires_every_original_observation
}

pub fn retry(original: ReceiverSnapshot<'_>, fresh: ReceiverSnapshot<'_>) {
    let actual = retry_receiver_matches(original, fresh);
    let unbound = ReceiverSnapshot { retirement: None, identity: None, binding: None };
    let target = RetirementTarget { handle: "r", identity: RetirementIdentity { uid: "u", container: Some("c"), restart: Some(0) } };
    let retained = ReceiverSnapshot { retirement: Some(target), ..unbound };
    let absent = retry_receiver_matches(unbound, unbound);
    let exact = retry_receiver_matches(retained, retained);
    let changed = retry_receiver_matches(retained, unbound);
    assert(actual == (original.retirement is Some && receiver_snapshot_equal(original, fresh)) && !absent && exact && !changed); // checks retry_receiver_rule with hosted_receiver_selection::retry in hosted_receiver_selection::retry_snapshot_requires_every_original_observation
}

pub fn control(original: &str, fresh: Option<&str>, original_token: Option<&str>, fresh_token: Option<&str>) {
    let actual = retry_control_matches(original, fresh, original_token, fresh_token);
    proof { reveal_strlit("http://fixture.invalid/"); reveal_strlit("token"); reveal_strlit(""); }
    let exact = retry_control_matches("http://fixture.invalid/", Some("http://fixture.invalid/"), Some("token"), Some("token"));
    let absent = retry_control_matches("http://fixture.invalid/", None, None, None);
    let changed = retry_control_matches("http://fixture.invalid/", Some("http://fixture.invalid/"), None, Some(""));
    assert(actual == ((fresh matches Some(url) && url@ == original@) && match (original_token, fresh_token) { (Some(left), Some(right)) => left@ == right@, (None, None) => true, _ => false }) && exact && !absent && !changed); // checks retry_control_rule with hosted_receiver_selection::control in hosted_receiver_selection::retry_control_preserves_url_and_token_absence
}


pub fn acknowledgement(protocol: u32, required: u32, echoed: ReadyOwner<'_>, retained: ReadyOwner<'_>) {
    let ghost exact = (echoed.protocol, echoed.agent_id@, echoed.instance_id@, echoed.epoch)
        == (retained.protocol, retained.agent_id@, retained.instance_id@, retained.epoch);
    let actual = owner_acknowledgement_refusal(protocol, required, echoed, retained);
    let wrong_both = owner_acknowledgement_refusal(2, 1,
        ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 },
        ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 4 });
    let wrong_owner = owner_acknowledgement_refusal(1, 1,
        ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 },
        ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 4 });
    let accepted = owner_acknowledgement_refusal(1, 1,
        ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 },
        ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 });
    assert((match actual { None => protocol == required && exact, Some(AcknowledgementRefusal::ProtocolMismatch) => protocol != required, Some(AcknowledgementRefusal::AuthorityLost) => protocol == required && !exact }) // checks owner_acknowledgement_rule with hosted_receiver_selection::acknowledgement in hosted_receiver_selection::acknowledgement_and_live_owner_require_exact_coordinates
        && wrong_both == Some(AcknowledgementRefusal::ProtocolMismatch) && wrong_owner == Some(AcknowledgementRefusal::AuthorityLost) && accepted is None);
}

pub fn live_owner(current: Option<ReadyOwner<'_>>, retained: ReadyOwner<'_>) {
    let ghost expected = match &current { None => false, Some(owner) => (owner.protocol, owner.agent_id@, owner.instance_id@, owner.epoch) == (retained.protocol, retained.agent_id@, retained.instance_id@, retained.epoch) };
    let actual = current_receiver_owner_matches(current, retained);
    let absent = current_receiver_owner_matches(None, ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 });
    let exact = current_receiver_owner_matches(Some(ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 }), ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 });
    assert(actual == expected && !absent && exact); // checks current_receiver_owner_rule with hosted_receiver_selection::live_owner in hosted_receiver_selection::acknowledgement_and_live_owner_require_exact_coordinates
}

pub fn lease_owner(current: ReadyOwner<'_>, retained: ReadyOwner<'_>, requested: &str) {
    let ghost same = (current.protocol, current.agent_id@, current.instance_id@, current.epoch) == (retained.protocol, retained.agent_id@, retained.instance_id@, retained.epoch) && retained.agent_id@ == requested@;
    let actual = receiver_lease_owner_matches(current, retained, requested);
    proof { reveal_strlit("agent"); reveal_strlit("other"); }
    let wrong = receiver_lease_owner_matches(ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 }, ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 }, "other");
    let exact = receiver_lease_owner_matches(ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 }, ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "instance", epoch: 3 }, "agent");
    assert(actual == same && !wrong && exact); // checks receiver_lease_owner_rule with hosted_receiver_selection::lease_owner in hosted_receiver_selection::acknowledgement_and_live_owner_require_exact_coordinates
}

pub fn native_lease(observation: Option<NativeLeaseObservation<'_>>) {
    let actual = native_lease_identity(observation);
    proof {
        reveal_strlit("");
        reveal_strlit("sandbox");
        assert(""@.len() == 0);
        assert("sandbox"@.len() == 7);
    }
    let direct = native_lease_identity(None);
    let missing = native_lease_identity(Some(NativeLeaseObservation { sandbox: None, generation: Some(1) }));
    let empty = native_lease_identity(Some(NativeLeaseObservation { sandbox: Some(""), generation: Some(1) }));
    let zero = native_lease_identity(Some(NativeLeaseObservation { sandbox: Some("sandbox"), generation: Some(0) }));
    let valid = native_lease_identity(Some(NativeLeaseObservation { sandbox: Some("sandbox"), generation: Some(1) }));
    let ghost exact = match observation {
        None => actual is Ok && actual->Ok_0 is None,
        Some(input) => match (input.sandbox, input.generation) {
            (Some(sandbox), Some(generation)) if sandbox@.len() > 0 && generation > 0 =>
                actual is Ok && actual->Ok_0 is Some
                    && actual->Ok_0->Some_0.0@ == sandbox@
                    && actual->Ok_0->Some_0.1 == generation,
            _ => actual is Err,
        },
    };
    assert(exact && direct is Ok && direct->Ok_0 is None && missing is Err && empty is Err && zero is Err // checks native_lease_identity_rule with hosted_receiver_selection::native_lease in hosted_receiver_selection::native_lease_requires_nonempty_sandbox_and_positive_generation
        && valid is Ok && valid->Ok_0 is Some && valid->Ok_0->Some_0.0@ == "sandbox"@ && valid->Ok_0->Some_0.1 == 1);
}


pub fn cache_gate(prerequisite: bool, observed: Option<bool>) {
    let actual = held_receiver_cache_admitted(prerequisite, observed);
    let unobserved = held_receiver_cache_admitted(true, None);
    let refused = held_receiver_cache_admitted(true, Some(false));
    let stale = held_receiver_cache_admitted(false, Some(true));
    let held = held_receiver_cache_admitted(true, Some(true));
    assert(actual == (prerequisite && observed == Some(true)) && !unobserved && !refused && !stale && held); // checks held_receiver_cache_gate_rule with hosted_receiver_selection::cache_gate in hosted_receiver_selection::held_receiver_cache_requires_both_current_observations
}

}
