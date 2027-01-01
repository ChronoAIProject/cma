#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::std_specs::iter::IteratorSpec;

#[cfg(verus_keep_ghost)]
include!("response_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const RESPONSE_BYTES: usize = 4 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_declared_length_rule(length, result)))]
pub fn provider_declared_length_allowed(length: Option<u64>) -> bool {
    match length {
        Some(length) => length <= RESPONSE_BYTES as u64,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_body_chunk_rule(held, additional, result)))]
pub fn provider_body_chunk_allowed(held: usize, additional: usize) -> bool {
    held <= RESPONSE_BYTES && additional <= RESPONSE_BYTES - held
}

// RFC 9110 §15 defines 2xx as successful and §15.5.5 defines 404 as Not Found.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_http_status_rule(code, result)))]
pub fn provider_http_success(code: u16) -> bool {
    matches!(code, 200..=299)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_http_delete_rule(code, result)))]
pub fn provider_http_delete_complete(code: u16) -> bool {
    provider_http_success(code) || code == 404
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProviderPageAction {
    Complete,
    Continue,
    Incomplete { pages: u32, page_size: u32 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_page_action_rule(
    current, maximum, advertised, result
)))]
pub fn provider_page_action(
    current: u32,
    maximum: u32,
    advertised: Option<(bool, u32)>,
) -> ProviderPageAction {
    match advertised {
        Some((true, page_size)) if current == maximum => ProviderPageAction::Incomplete {
            pages: current,
            page_size,
        },
        Some((true, _)) => ProviderPageAction::Continue,
        _ => ProviderPageAction::Complete,
    }
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_DETAIL_CHARS: usize = 300;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_detail_prefix_rule(body@, result.0@, result.1)))]
pub fn provider_detail_prefix(body: &str) -> (Vec<char>, &'static str) {
    let mut chars = body.chars();
    let mut prefix = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            prefix.len() <= MAX_DETAIL_CHARS,
            prefix.len() <= body@.len(),
            prefix@ == body@.take(prefix.len() as int),
            chars.remaining() == body@.skip(prefix.len() as int),
        decreases MAX_DETAIL_CHARS - prefix.len(),
    ))]
    while prefix.len() < MAX_DETAIL_CHARS {
        let Some(scalar) = chars.next() else {
            return (prefix, "");
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(chars.remaining() =~= body@.skip(prefix.len() + 1));
            assert(scalar == body@[prefix.len() as int]);
            assert(prefix@.push(scalar) =~= body@.take(prefix.len() + 1));
        }
        prefix.push(scalar);
    }
    let suffix = if chars.next().is_some() { "..." } else { "" };
    (prefix, suffix)
}
