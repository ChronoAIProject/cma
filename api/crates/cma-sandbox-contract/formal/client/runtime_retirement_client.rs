use cma_sandbox_contract::runtime_retirement::{
    retirement_challenge_refusal, retirement_challenge_unavailable, retirement_receiver_identity,
    ChallengeRefusal, RetirementPod, RetirementReceiverIdentity, RetirementReceiverIdentityFault,
};
use vstd::prelude::*;

verus! {

pub fn check_retirement_pod_uid_only(receiver: &RetirementPod) {
    let actual = receiver.is_uid_only();
    let ghost expected = match (&receiver.container_id, receiver.restart_count) {
        (None, None) => true,
        _ => false,
    };
    assert(actual == expected); // checks retirement_pod_uid_only_rule with check_retirement_pod_uid_only in runtime_retirement::only_a_receiver_with_neither_incarnation_field_is_uid_only
}

pub fn check_retirement_challenge_refusal(status: u16) {
    use ChallengeRefusal::*;
    let actual = retirement_challenge_refusal(status);
    let ghost exact_refusal = (actual == Some(NotFound) <==> status == 404)
        && (actual == Some(Authentication) <==> (status == 401 || status == 403))
        && (actual == Some(MethodNotAllowed) <==> status == 405)
        && (actual == Some(ServerError) <==> (500 <= status && status <= 599))
        && (actual is None <==> (status != 404 && status != 401 && status != 403 && status != 405 && (status < 500 || status > 599)));
    assert(exact_refusal); // checks retirement_challenge_refusal_rule with check_retirement_challenge_refusal in runtime_retirement::challenge_status_keeps_the_two_original_evidence_sets
}

pub fn check_retirement_challenge_unavailable(status: u16) {
    let actual = retirement_challenge_unavailable(status);
    assert(actual == (status == 404 || !(status < 500 || status > 599))); // checks retirement_challenge_unavailable_rule with check_retirement_challenge_unavailable in runtime_retirement::challenge_status_keeps_the_two_original_evidence_sets
}

pub fn check_retirement_receiver_identity<'a>(
    pod_uid: &'a str,
    container_id: Option<&'a str>,
    restart_count: Option<i32>,
) {
    use RetirementReceiverIdentityFault::*;
    let observed = retirement_receiver_identity(pod_uid, container_id, restart_count);
    let ghost expected = match (container_id, restart_count) {
        (None, _) => Err(MissingContainer),
        (Some(_), None) => Err(MissingRestartCount),
        (Some(container), Some(restarts)) => {
            if pod_uid@.len() == 0 || container@.len() == 0 || restarts < 0 {
                Err(InvalidIdentity)
            } else {
                Ok(RetirementReceiverIdentity {
                    pod_uid,
                    container_id: container,
                    restart_count: restarts,
                })
            }
        },
    };
    let first_incarnation = retirement_receiver_identity("pod-fixture", Some("container-fixture"), Some(0));
    let missing_container = retirement_receiver_identity("pod-fixture", None, Some(0));
    proof {
        reveal_strlit("pod-fixture");
        reveal_strlit("container-fixture");
    }
    let ghost expected_first = RetirementReceiverIdentity {
        pod_uid: "pod-fixture",
        container_id: "container-fixture",
        restart_count: 0,
    };
    assert(observed == expected && first_incarnation == Ok(expected_first) && missing_container == Err(MissingContainer)); // checks retirement_receiver_identity_rule with check_retirement_receiver_identity in runtime_retirement::receiver_identity_keeps_refusal_order_and_original_incarnation
}

}
