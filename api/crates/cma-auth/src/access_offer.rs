//! Decisions about the exchange offered to this application.
use crate::{
    access_gap::{binding_offer, BindingOffer},
    person_access::{
        fetch_answer, handle_answer, may_ask, FetchAnswer, HandleAnswer, OfferState,
        OFFER_LIFETIME_NS,
    },
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_offer_spec.rs");

/// Non-null members of the issuer's reply and whether its extra issuance fields decoded.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IssuanceFields {
    pub binding_id: bool,
    pub access_token: bool,
    pub readable: bool,
    pub refresh_token: bool,
    pub token_type: bool,
    pub issued_token_type: bool,
    pub expires_in: bool,
}

// Rule — Only a refusal without issuance evidence can disable the exchange. A consent refusal needs a usable link.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures refusal_answer_rule(status, code, fields, link, result)
))]
pub fn refusal_answer(
    status: u16,
    code: &str,
    fields: IssuanceFields,
    link: bool,
) -> Option<FetchAnswer> {
    let named = if fields.binding_id || fields.access_token {
        None
    } else {
        Some(code)
    };
    let answer = fetch_answer(status, named, false, None);
    match answer {
        FetchAnswer::NotOffered
            if !fields.readable
                || fields.refresh_token
                || fields.token_type
                || fields.issued_token_type
                || fields.expires_in =>
        {
            Some(FetchAnswer::Unclear)
        }
        FetchAnswer::ConsentNeeded if !link => None,
        _ => Some(answer),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Probe,
    Binding,
    Renewal,
}

/// The observation at one boundary of the application exchange.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferEvent<'a> {
    Read(Option<(OfferState, u128)>),
    Ordinary {
        provider: bool,
        state: OfferState,
        age_ns: u128,
    },
    Off {
        state: OfferState,
        age_ns: u128,
    },
    Write {
        locked: bool,
        state: OfferState,
    },
    Start {
        provider: bool,
    },
    Interval(u8),
    Probe {
        off: bool,
        configured: bool,
    },
    Bind {
        off: bool,
    },
    Prepare {
        configured: bool,
        signed: bool,
        identity: bool,
    },
    Status(Endpoint, u16),
    Buffer {
        renewal: bool,
        length: Option<u64>,
        range: bool,
        link: bool,
        multipart: bool,
        buffered: usize,
        incoming: usize,
    },
    Object(Option<u8>),
    Probed(Option<u16>, Option<&'a str>),
    Finished {
        answer: Option<FetchAnswer>,
        unused: bool,
    },
    RenewalBody {
        timed_out: bool,
        provider_error: bool,
        first: Option<u8>,
    },
    Renewed {
        status: u16,
        code: Option<&'a str>,
        token: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferStep {
    Snapshot(OfferState, u128),
    Permit,
    Skip,
    Record(OfferState),
    SleepMillis(u64),
    SendSeconds(u64),
    Identity,
    Bearer,
    ReadProbe,
    ReadBinding,
    ReadRefusal,
    ReadToken,
    StatusOnly(FetchAnswer),
    ProbeResult(BindingOffer, Option<OfferState>),
    ReturnUnused,
    Timeout,
    ProviderError,
    Unclear,
    Handle(HandleAnswer),
}

// Rule — Only recent definite answers govern admission. Bound each exchange and keep uncertain replies and unused bindings out of the cache.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures offer_step_rule(event, result)
))]
pub fn offer_step(event: OfferEvent<'_>) -> OfferStep {
    use OfferEvent::*;
    use OfferStep::*;
    match event {
        Read(Some((state, age))) => Snapshot(state, age),
        Read(None) => Snapshot(OfferState::Unknown, 0),
        Ordinary {
            provider,
            state,
            age_ns,
        } => {
            if provider && may_ask(state, age_ns) {
                Permit
            } else {
                Skip
            }
        }
        Off { state, age_ns } => {
            if matches!(state, OfferState::Off) && age_ns <= OFFER_LIFETIME_NS {
                Permit
            } else {
                Skip
            }
        }
        Write {
            locked: true,
            state,
        } => Record(state),
        Write { .. } => Skip,
        Start { provider: true } => Permit,
        Start { .. } => Skip,
        Interval(sample) => SleepMillis(300_000 - 19 * sample as u64),
        Probe {
            off: false,
            configured: true,
        } => SendSeconds(2),
        Probe { .. } => ProbeResult(BindingOffer::Off, None),
        Bind { off: true } => StatusOnly(FetchAnswer::NotOffered),
        Bind { off: false } => SendSeconds(10),
        Prepare {
            configured: true,
            signed: true,
            identity: true,
        } => Identity,
        Prepare {
            configured: true,
            signed: true,
            identity: false,
        } => Bearer,
        Prepare { .. } => Unclear,
        Status(Endpoint::Probe, 400 | 403) => ReadProbe,
        Status(Endpoint::Binding, 201) => ReadBinding,
        Status(Endpoint::Binding, 400 | 403 | 409) | Status(Endpoint::Renewal, 403) => ReadRefusal,
        Status(Endpoint::Renewal, 200 | 400) => ReadToken,
        Status(_, status) => StatusOnly(fetch_answer(status, None, false, None)),
        Buffer {
            renewal,
            length,
            range,
            link,
            multipart,
            buffered,
            incoming,
        } => {
            let bound: usize = if renewal { 65_536 } else { 16_384 };
            if range
                || link
                || multipart
                || matches!(length, Some(n) if n > bound as u64)
                || buffered > bound
                || incoming > bound - buffered
            {
                Skip
            } else {
                Permit
            }
        }
        RenewalBody {
            timed_out: true, ..
        } => Timeout,
        RenewalBody {
            provider_error: true,
            ..
        } => ProviderError,
        RenewalBody {
            first: Some(b'{'), ..
        }
        | Object(Some(b'{')) => Permit,
        RenewalBody { .. } => Unclear,
        Object(_) => Skip,
        Probed(status, code) => {
            let offer = binding_offer(status, code);
            let update = match (offer, status) {
                (BindingOffer::Offered, _) => Some(OfferState::Offered),
                (_, Some(s)) => match fetch_answer(s, code, false, None) {
                    FetchAnswer::NotOffered | FetchAnswer::NotKnown => Some(OfferState::Off),
                    _ => None,
                },
                _ => None,
            };
            ProbeResult(offer, update)
        }
        Finished { unused: true, .. } => ReturnUnused,
        Finished { answer: None, .. } => Unclear,
        Finished {
            answer: Some(FetchAnswer::Fetched),
            ..
        } => Record(OfferState::Offered),
        Finished {
            answer: Some(FetchAnswer::NotOffered | FetchAnswer::NotKnown),
            ..
        } => Record(OfferState::Off),
        Finished { .. } => Skip,
        Renewed {
            status,
            code,
            token,
        } => Handle(handle_answer(status, code, token)),
    }
}
