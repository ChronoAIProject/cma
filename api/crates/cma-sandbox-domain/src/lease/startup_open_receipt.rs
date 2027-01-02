//! Qualification of a numbered original Open receipt before Ready publication.
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_open_receipt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StartupOpenReceipt<'a> {
    pub authority_fence: u64,
    pub originating_fence: u64,
    pub runtime_generation: u64,
    pub operation: &'a str,
    pub conversation: &'a str,
    pub digest: &'a str,
    pub effect_key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupOpenReceiptStep {
    Refused,
    ReadTime,
    ReadKey,
    Accepted,
}

/// Rule — Bind the recorded Open to its original fence, generation, digest, time, operation, conversation and exact effect key in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    startup_open_receipt_step_result(receipt, time, key, result),
))]
pub fn startup_open_receipt_step(
    receipt: StartupOpenReceipt<'_>,
    time: Option<Option<u64>>,
    key: Option<&str>,
) -> StartupOpenReceiptStep {
    use StartupOpenReceiptStep::*;
    if receipt.authority_fence < receipt.originating_fence || receipt.runtime_generation == 0 {
        return Refused;
    }
    let digest = receipt.digest.as_bytes();
    if digest.len() != 64 || !digest.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == startup_open_digest_byte(*byte)))]
        |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    ) {
        return Refused;
    }
    match time {
        None => return ReadTime,
        Some(None) => return Refused,
        Some(Some(_)) => (),
    }
    if receipt.originating_fence == 0
        || !nonblank(receipt.operation)
        || !nonblank(receipt.conversation)
    {
        return Refused;
    }
    match key {
        None => ReadKey,
        Some(expected) if receipt.effect_key == expected => Accepted,
        Some(_) => Refused,
    }
}
