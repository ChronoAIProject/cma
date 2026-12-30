use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn consent_request_rule(
    time: Option<u64>, stored: &str, owner: &str, result: Result<u64, SandboxStoreError>,
) -> bool {
    let accepted = time is Some && stored@ == owner@;
    &&& (result is Ok <==> accepted)
    &&& result is Ok ==> result->Ok_0 == time->0
    &&& result is Err ==> match result {
        Err(SandboxStoreError::InvalidTransaction(message)) => {
            ||| time is None && message@ == "consented pause time is invalid"@
            ||| time is Some && stored@ != owner@ && message@ == "consented pause owner differs"@
        }
        _ => false,
    }
}

pub open spec fn consent_header_rule(status: SandboxStatus, agents: usize, result: bool) -> bool {
    result == (status is Active && agents > 0)
}

pub open spec fn consent_activity_rule(activity: &ConsentActivity<'_>, now: u64, result: bool) -> bool {
    let settled = activity.status is Ready || activity.status is Paused;
    let busy = activity.active_turn is Some || activity.work_pending || activity.stop_requested || activity.queued;
    let session = activity.conversation is Some && 0 < activity.conversation->0.spec_bytes().len() <= 512
        && activity.generation is Some && activity.generation->0 > 0;
    let head = activity.log is Some && activity.sequence > 0
        && activity.log->0.agent@ == activity.agent@ && activity.log->0.sequence == activity.sequence
        && activity.log->0.appended is Some && activity.log->0.appended->0 <= now;
    result == (settled && !busy && session && head)
}

}
