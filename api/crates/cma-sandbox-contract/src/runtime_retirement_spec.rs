verus! {

pub open spec fn retirement_pod_uid_only_rule(receiver: &RetirementPod) -> bool {
    receiver.container_id is None && receiver.restart_count is None
}

pub open spec fn retirement_challenge_refusal_rule(status: u16) -> Option<ChallengeRefusal> {
    if status == 404 {
        Some(ChallengeRefusal::NotFound)
    } else if status == 401 || status == 403 {
        Some(ChallengeRefusal::Authentication)
    } else if status == 405 {
        Some(ChallengeRefusal::MethodNotAllowed)
    } else if 500 <= status && status < 600 {
        Some(ChallengeRefusal::ServerError)
    } else {
        None
    }
}

pub open spec fn retirement_challenge_unavailable_rule(status: u16) -> bool {
    status == 404 || (500 <= status && status < 600)
}

pub open spec fn retirement_receiver_identity_rule<'a>(
    pod_uid: &'a str,
    container_id: Option<&'a str>,
    restart_count: Option<i32>,
    result: Result<RetirementReceiverIdentity<'a>, RetirementReceiverIdentityFault>,
) -> bool {
    use RetirementReceiverIdentityFault::*;
    &&& (result == Err(MissingContainer) <==> container_id is None)
    &&& (result == Err(MissingRestartCount) <==> container_id is Some && restart_count is None)
    &&& match (container_id, restart_count) {
        (Some(container), Some(restarts)) => {
            let valid = pod_uid@.len() > 0 && container@.len() > 0 && restarts >= 0;
            if valid {
                result == Ok(RetirementReceiverIdentity {
                    pod_uid,
                    container_id: container,
                    restart_count: restarts,
                })
            } else {
                result == Err(InvalidIdentity)
            }
        },
        _ => true,
    }
}

}
