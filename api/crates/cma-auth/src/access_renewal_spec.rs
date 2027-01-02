verus! {

pub open spec fn renewal_step_rule(point: RenewalPoint, result: RenewalStep) -> bool {
    match point {
        RenewalPoint::Clock { present, expired, near, renewable } => {
            let due = present && ((renewable && near) || (!renewable && expired));
            &&& result is Ordinary <==> due
            &&& result is Skip <==> !due
        }
        RenewalPoint::Start { forced, renewable, provider, due } => {
            &&& result is Force <==> forced && renewable
            &&& result is Ordinary <==> !forced && provider && due
            &&& result is Skip <==> (forced && !renewable) || (!forced && (!provider || !due))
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
            let allowed = !handle || !off;
            &&& result is Skip <==> !allowed
            &&& result is Invalidate <==> allowed && !forced && token
            &&& result is Ordinary <==> allowed && (forced || !token)
        }
        RenewalPoint::Resolve { ended, token } => {
            &&& result is Invalidate <==> ended && token
            &&& result is Ordinary <==> !ended || !token
        }
        RenewalPoint::Reread { replaced, advanced, failed, handle, off } => {
            let unchanged = !replaced && !advanced;
            let suppressed = handle && off && failed;
            &&& result is Adopt <==> !unchanged || suppressed
            &&& result is Propagate <==> unchanged && !suppressed
        }
    }
}

pub open spec fn lease_update_rule(
    incarnation: bool, generation: bool, holder: bool, live: bool,
    issued: bool, handover: bool, token: bool, result: LeaseUpdate,
) -> bool {
    let owned = incarnation && generation && holder && live;
    &&& result is Lost <==> !owned
    &&& result is Install <==> owned && issued
    &&& result is Handover <==> owned && !issued && handover && token
    &&& result is MissingToken <==> owned && !issued && handover && !token
    &&& result is Clear <==> owned && !issued && !handover
}

pub open spec fn verification_step_rule(point: VerificationPoint, result: VerificationStep) -> bool {
    match point {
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
            &&& result is Verify <==> owner && usable
            &&& result is Retained <==> owner && !usable
        }
        VerificationPoint::Lookup { read, poll, ordinary } => {
            &&& result is Poll <==> ordinary && poll
            &&& result is Read <==> ordinary && read && !poll
            &&& result is Profile <==> !ordinary || (!read && !poll)
        }
        VerificationPoint::Failure { publication, rejected, retryable } => {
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
        ExchangePoint::Response { status, handle, multipart } => {
            let server_fault = status == 502 || status == 503;
            let normal = status != 429 && !server_fault;
            let success = 200 <= status < 300;
            &&& result is Limited <==> status == 429
            &&& result is Transient <==> server_fault
            &&& result is Handle <==> normal && handle
            &&& result is ReadError <==> !handle && status == 400
            &&& result is Unavailable <==> normal && !handle && !success && status != 400
            &&& result is Invalid <==> !handle && success && multipart
            &&& result is ReadToken <==> !handle && success && !multipart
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
