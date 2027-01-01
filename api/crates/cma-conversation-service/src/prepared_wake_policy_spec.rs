use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn prepared_handoff_available_rule(held: usize, available: bool) -> bool {
    available <==> held < 1024
}

pub open spec fn prepared_bucket_owned_rule(owned: &[u16], bucket: u16, retain: bool) -> bool {
    retain <==> exists|i: int| 0 <= i < owned@.len() && #[trigger] owned@[i] == bucket
}

pub open spec fn prepared_wake_route_rule<P>(
    observed: &WakeRoute<P>,
    plan: &WakePlan<P>,
) -> bool {
    match plan {
        WakePlan::Forward(peer) => observed == WakeRoute::Peer(*peer),
        WakePlan::Hold { notify: true, log_missing_owner: false } => observed is Local,
        WakePlan::Hold { notify: false, log_missing_owner: true } => observed is NoOwner || observed is NoCurrentView,
        WakePlan::Hold { notify: false, log_missing_owner: false } => observed is Unrouted,
        WakePlan::Hold { notify: true, log_missing_owner: true } => false,
    }
}

pub open spec fn prepared_reply_rule(status: u16, reply: PreparedReply) -> bool {
    match reply {
        PreparedReply::Accepted => status == 204,
        PreparedReply::Unsupported => status == 404,
        PreparedReply::Backpressure => status == 429,
        PreparedReply::Refused => status != 204 && status != 404 && status != 429,
    }
}

pub open spec fn prepared_receipt_control(ch: char) -> bool {
    (ch as u32) < 32 || 127 <= (ch as u32) < 160
}

pub open spec fn prepared_receipt_field_rule(value: &str, required: bool, valid: bool) -> bool {
    valid <==> ((!required || value@.len() > 0) && value.spec_bytes().len() <= 256
        && forall|i: int| 0 <= i < value@.len() ==> !prepared_receipt_control(#[trigger] value@[i]))
}

pub open spec fn prepared_receipt_fields_rule(required: Seq<&str>, pod_uid: &str, valid: bool) -> bool {
    let all_required = forall |i: int| 0 <= i < required.len() ==> prepared_receipt_field_rule(#[trigger] required[i], true, true);
    valid <==> all_required && prepared_receipt_field_rule(pod_uid, false, true)
}

pub open spec fn prepared_window_full_rule(attempts: u32, full: bool) -> bool {
    full <==> attempts >= 8
}

pub open spec fn prepared_attempt_rule(attempts: u32, cooling: bool, action: PreparedAttempt) -> bool {
    match action {
        PreparedAttempt::Send { attempt, reset_cooldown: false } => attempts < 8 && attempt == (attempts as int) + 1,
        PreparedAttempt::Send { attempt, reset_cooldown: true } => attempts >= 8 && !cooling && attempt == 1,
        PreparedAttempt::Wait => attempts >= 8 && cooling,
    }
}

}
