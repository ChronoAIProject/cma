verus! {

pub open spec fn fencing_fields_rule(
    incarnation: &str, lease: Option<(&str, bool)>, token: bool,
    result: (bool, Option<(bool, bool, bool)>),
) -> bool {
    &&& result.0 <==> incarnation@.len() > 0
    &&& result.1.is_some() <==> lease.is_some()
    &&& lease.is_some() ==> result.1.unwrap() == (
        lease.unwrap().0@.len() > 0, lease.unwrap().1, token,
    )
}

pub open spec fn renewal_source_rule(trimmed: Option<&str>, handle: bool, result: Renewal) -> bool {
    let usable = trimmed.is_some() && trimmed.unwrap()@.len() > 0;
    &&& result is SignIn <==> usable
    &&& result is Handle <==> !usable && handle
    &&& result is Absent <==> !usable && !handle
}

pub open spec fn startup_matches_rule(
    owner: &str, subject: &str, initial: &str, before: AccessIdentity,
    captured: Option<(&str, AccessIdentity)>, result: bool,
) -> bool {
    match captured {
        None => !result,
        Some((current, now)) => person_access::same_access_rule(owner, subject, initial, current, before, now, result),
    }
}

pub open spec fn binding_evidence_rule(
    status: u16, access: Option<(bool, bool)>, bearer: Option<bool>, issued: Option<&str>,
    lifetime: Option<u64>, refresh: bool, result: bool,
) -> bool {
    let fields = access.is_some() || bearer.is_some() || issued.is_some() || lifetime.is_some() || refresh;
    let valid = access.is_some() && !access.unwrap().0 && access.unwrap().1
        && bearer.is_some() && bearer.unwrap()
        && (issued.is_none() || issued.unwrap()@ =~= "urn:ietf:params:oauth:token-type:access_token"@)
        && lifetime.is_some() && 1 <= lifetime.unwrap() <= 300 && !refresh;
    result <==> (status == 400 && fields) || (status == 200 && valid)
}

pub open spec fn renewal_step_rule(point: RenewalPoint, result: RenewalStep) -> bool {
    match point {
        RenewalPoint::Conflict { attempts } => {
            &&& result is Ordinary <==> attempts < 32
            &&& result is Propagate <==> attempts >= 32
        }
        RenewalPoint::Clock { present, remaining_nanos, renewable } => {
            let margin: nat = if renewable { 60 * 1000000000 } else { 0 };
            let due = present && (remaining_nanos.is_none() || remaining_nanos.unwrap() <= margin);
            &&& result is Ordinary <==> due
            &&& result is Skip <==> !due
        }
        RenewalPoint::Start { forced, renewable, provider, due } => {
            &&& result is Force <==> forced && renewable
            &&& result is CheckDue <==> !forced && due.is_none()
            &&& result is Ordinary <==> !forced && provider && due.is_some() && due.unwrap()
            &&& result is Skip <==> (forced && !renewable)
                || (!forced && due.is_some() && (!provider || !due.unwrap()))
        }
        RenewalPoint::First { handle } => {
            &&& result is Force <==> handle
            &&& result is Skip <==> !handle
        }
        RenewalPoint::Refused { owner, same, renewable } => {
            &&& result is WrongOwner <==> !owner
            &&& result is Adopt <==> owner && !same
            &&& result is Force <==> owner && same && renewable
            &&& result is Skip <==> owner && same && !renewable
        }
        RenewalPoint::Acquire { handle, off, forced, token } => {
            let allowed = !handle || (off.is_some() && !off.unwrap());
            &&& result is CheckOffer <==> handle && off.is_none()
            &&& result is Skip <==> handle && off.is_some() && off.unwrap()
            &&& result is Invalidate <==> allowed && !forced && token
            &&& result is Ordinary <==> allowed && (forced || !token)
        }
        RenewalPoint::Resolve { ended, token } => {
            &&& result is Invalidate <==> ended && token
            &&& result is Ordinary <==> !ended || !token
        }
        RenewalPoint::Reread { replaced, advanced, failed, handle, off } => {
            let unchanged = !replaced && !advanced;
            let suppressed = handle && failed && off.is_some() && off.unwrap();
            &&& result is CheckOffer <==> unchanged && failed && handle && off.is_none()
            &&& result is Adopt <==> !unchanged || suppressed
            &&& result is Propagate <==> unchanged && (!failed || !handle || (off.is_some() && !off.unwrap()))
        }
    }
}

pub open spec fn lease_update_rule(
    incarnation: bool, generation: bool, holder: bool, live: Option<bool>,
    counters: (bool, bool), issued: bool, handover: Option<bool>, result: LeaseUpdate,
) -> bool {
    let matched = incarnation && generation && holder;
    let owned = matched && live.is_some() && live.unwrap();
    let ready = owned && counters.0 && counters.1;
    &&& result is Lost <==> !matched || (live.is_some() && !live.unwrap())
    &&& result is CheckExpiry <==> matched && live.is_none()
    &&& result is Exhausted <==> owned && !ready
    &&& result is Install <==> ready && issued
    &&& result is Handover <==> ready && !issued && handover.is_some() && handover.unwrap()
    &&& result is MissingToken <==> ready && !issued && handover.is_some() && !handover.unwrap()
    &&& result is Clear <==> ready && !issued && handover.is_none()
}

pub open spec fn verification_step_rule(point: VerificationPoint, result: VerificationStep) -> bool {
    match point {
        VerificationPoint::Record { handle, token, fenced } => {
            &&& result is MissingToken <==> handle && !token
            &&& result is Refuse <==> (!handle || token) && !fenced
            &&& result is Return <==> (!handle || token) && fenced
        }
        VerificationPoint::Usable { live, blank } => {
            &&& result is Token <==> live && !blank
            &&& result is Refuse <==> !live || blank
        }
        VerificationPoint::Capture { valid, handle, usable } => {
            &&& result is Binding <==> valid && handle
            &&& result is Token <==> valid && !handle && usable
            &&& result is Refuse <==> !valid || (!handle && !usable)
        }
        VerificationPoint::Submission { changed, handle } => {
            &&& result is Reread <==> changed && handle
            &&& result is Return <==> !changed || !handle
        }
        VerificationPoint::Successor { owner, handle, successor, live, usable, budget } => {
            let permitted = owner && handle && successor && live && usable && budget;
            &&& result is Verify <==> permitted
            &&& result is Refuse <==> !permitted
        }
        VerificationPoint::Verified { live } => {
            &&& result is Return <==> live
            &&& result is Refuse <==> !live
        }
        VerificationPoint::Open { owner, usable } => {
            &&& result is Refuse <==> !owner
            &&& result is CheckToken <==> owner && usable.is_none()
            &&& result is Verify <==> owner && usable.is_some() && usable.unwrap()
            &&& result is Retained <==> owner && usable.is_some() && !usable.unwrap()
        }
        VerificationPoint::Lookup { read, poll, ordinary } => {
            &&& result is Poll <==> ordinary && poll
            &&& result is Read <==> ordinary && read && !poll
            &&& result is Profile <==> !ordinary || (!read && !poll)
        }
        VerificationPoint::Failure { publication, rejected, transient, limited, incomplete } => {
            let retryable = transient || limited || incomplete;
            &&& result is PublicationChanged <==> publication
            &&& result is Rejected <==> !publication && rejected
            &&& result is Retry <==> !publication && !rejected && retryable
            &&& result is Refuse <==> !publication && !rejected && !retryable
        }
        VerificationPoint::Evidence { owner, active, ordinary, led } => {
            let remember = ordinary && led;
            &&& result is Invalidate <==> !owner
            &&& result == (VerificationStep::Delegate { remember }) <==> owner && active
            &&& result == (VerificationStep::Inactive { remember }) <==> owner && !active
        }
        VerificationPoint::Custody { delegated, request, receipt } => {
            &&& result is Check <==> delegated
            &&& result is Require <==> !delegated && (!request || receipt)
            &&& result is Return <==> !delegated && request && !receipt
        }
    }
}

pub open spec fn exchange_step_rule(point: ExchangePoint, result: ExchangeStep) -> bool {
    match point {
        ExchangePoint::Response { status, handle } => {
            let server_fault = status == 502 || status == 503;
            let normal = status != 429 && !server_fault;
            let success = 200 <= status < 300;
            &&& result is Limited <==> status == 429
            &&& result is Transient <==> server_fault
            &&& result is Handle <==> normal && handle
            &&& result is ReadError <==> !handle && status == 400
            &&& result is Unavailable <==> normal && !handle && !success && status != 400
            &&& result is CheckHeader <==> !handle && success
        }
        ExchangePoint::ContentType { multipart } => {
            let invalid = multipart.is_some() && (multipart.unwrap().is_none() || multipart.unwrap().unwrap());
            &&& result is Invalid <==> invalid
            &&& result is ReadToken <==> !invalid
        }
        ExchangePoint::Refusal { invalid_grant } => {
            &&& result is End <==> invalid_grant
            &&& result is Unavailable <==> !invalid_grant
        }
        ExchangePoint::Token { access_blank, refresh_blank, zero_lifetime, refresh } => {
            let valid = !access_blank && !refresh_blank && !zero_lifetime;
            &&& result is EmptyAccess <==> access_blank
            &&& result is Unusable <==> !access_blank && (refresh_blank || zero_lifetime)
            &&& result is Replace <==> valid && refresh
            &&& result is Retain <==> valid && !refresh
        }
    }
}

}
