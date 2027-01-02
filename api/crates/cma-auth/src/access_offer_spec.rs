verus! {

pub open spec fn refusal_answer_rule(
    status: u16, code: &str, fields: IssuanceFields, link: bool, result: Option<FetchAnswer>,
) -> bool {
    let named = |of: u16, name: &str| !fields.binding_id && !fields.access_token
        && status == of && code@ =~= name@;
    let application = named(403, "exchange_not_allowed");
    let consent = named(409, "consent_required");
    let metadata = !fields.readable || fields.refresh_token || fields.token_type
        || fields.issued_token_type || fields.expires_in;
    if application && metadata {
        result == Some(FetchAnswer::Unclear)
    } else if consent && !link {
        result.is_none()
    } else {
        result == Some(if application { FetchAnswer::NotOffered }
            else if consent { FetchAnswer::ConsentNeeded }
            else if named(403, "person_required") { FetchAnswer::PersonNeeded }
            else if named(409, "account_inactive") { FetchAnswer::AccountClosed }
            else if named(409, "proof_used") || named(400, "invalid_proof") { FetchAnswer::ProofRefused }
            else if status == 404 || status == 405 { FetchAnswer::NotKnown }
            else { FetchAnswer::Unclear })
    }
}

pub open spec fn offer_step_rule(event: OfferEvent, result: OfferStep) -> bool {
    match event {
        OfferEvent::Read(entry) => {
            let pair = entry.unwrap_or((OfferState::Unknown, 0u128));
            result == OfferStep::Snapshot(pair.0, pair.1)
        }
        OfferEvent::Ordinary { provider, state, age_ns } => {
            let ask = provider && state is Offered && age_ns <= 600_000_000_000;
            &&& result is Permit <==> ask
            &&& result is Skip <==> !ask
        }
        OfferEvent::Off { state, age_ns } => {
            let recent = state is Off && age_ns <= 600_000_000_000;
            &&& result is Permit <==> recent
            &&& result is Skip <==> !recent
        }
        OfferEvent::Write { locked, state } => {
            &&& result == OfferStep::Record(state) <==> locked
            &&& result is Skip <==> !locked
        }
        OfferEvent::Start { provider } => {
            &&& result is Permit <==> provider
            &&& result is Skip <==> !provider
        }
        OfferEvent::Interval(sample) => {
            result matches OfferStep::SleepMillis(ms)
                && 295_155 <= ms <= 300_000 && ms + sample * 19 == 300_000
        }
        OfferEvent::Probe { off, configured } => {
            &&& result == OfferStep::SendSeconds(2) <==> !off && configured
            &&& result == OfferStep::ProbeResult(BindingOffer::Off, None) <==> off || !configured
        }
        OfferEvent::Bind { off } => {
            &&& result == OfferStep::SendSeconds(10) <==> !off
            &&& result == OfferStep::StatusOnly(FetchAnswer::NotOffered) <==> off
        }
        OfferEvent::Prepare { configured, signed, identity } => {
            &&& result is Unclear <==> !configured || !signed
            &&& result is Identity <==> configured && signed && identity
            &&& result is Bearer <==> configured && signed && !identity
        }
        OfferEvent::Status(endpoint, status) => {
            let probe = endpoint is Probe && (status == 400 || status == 403);
            let binding = endpoint is Binding && status == 201;
            let refusal = (endpoint is Binding && (status == 400 || status == 403 || status == 409))
                || (endpoint is Renewal && status == 403);
            let token = endpoint is Renewal && (status == 200 || status == 400);
            &&& result is ReadProbe <==> probe
            &&& result is ReadBinding <==> binding
            &&& result is ReadRefusal <==> refusal
            &&& result is ReadToken <==> token
            &&& !(probe || binding || refusal || token) ==> result == OfferStep::StatusOnly(
                if status == 404 || status == 405 { FetchAnswer::NotKnown } else { FetchAnswer::Unclear })
        }
        OfferEvent::Buffer { renewal, length, range, link, multipart, buffered, incoming } => {
            let limit: int = if renewal { 65536 } else { 16384 };
            let fits = !range && !link && !multipart && (length.is_none() || length.unwrap() <= limit)
                && buffered + incoming <= limit;
            &&& result is Permit <==> fits
            &&& result is Skip <==> !fits
        }
        OfferEvent::RenewalBody { timed_out, provider_error, first } => {
            let read = !timed_out && !provider_error;
            &&& result is Timeout <==> timed_out
            &&& result is ProviderError <==> !timed_out && provider_error
            &&& result is Permit <==> read && first == Some(123u8)
            &&& result is Unclear <==> read && first != Some(123u8)
        }
        OfferEvent::Object(first) => {
            &&& result is Permit <==> first == Some(123u8)
            &&& result is Skip <==> first != Some(123u8)
        }
        OfferEvent::Probed(status, code) => {
            let refused = status == Some(404u16) || status == Some(405u16)
                || (status == Some(403u16) && code.is_some() && code.unwrap()@ =~= "exchange_not_allowed"@);
            result matches OfferStep::ProbeResult(offer, update) && {
                &&& crate::access_gap::binding_offer_rule(status, code, offer)
                &&& update == Some(OfferState::Offered) <==> offer is Offered
                &&& update == Some(OfferState::Off) <==> refused
                &&& update.is_none() <==> !(offer is Offered) && !refused
            }
        }
        OfferEvent::Finished { answer, unused } => {
            let positive = answer == Some(FetchAnswer::Fetched);
            let negative = answer == Some(FetchAnswer::NotOffered) || answer == Some(FetchAnswer::NotKnown);
            &&& result is ReturnUnused <==> unused
            &&& result is Unclear <==> !unused && answer.is_none()
            &&& result == OfferStep::Record(OfferState::Offered) <==> !unused && positive
            &&& result == OfferStep::Record(OfferState::Off) <==> !unused && negative
            &&& result is Skip <==> !unused && answer.is_some() && !positive && !negative
        }
        OfferEvent::Renewed { status, code, token } => {
            result matches OfferStep::Handle(answer)
                && crate::person_access::handle_answer_rule(status, code, token, answer)
        }
    }
}

}
