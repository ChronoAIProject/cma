//! Decisions about the exchange offered to this application.
use crate::person_access::{fetch_answer, FetchAnswer};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_offer_spec.rs");

/// Non-null members of the issuer's reply. No token or binding bytes are needed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IssuanceFields {
    pub binding_id: bool,
    pub access_token: bool,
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
            if fields.refresh_token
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
