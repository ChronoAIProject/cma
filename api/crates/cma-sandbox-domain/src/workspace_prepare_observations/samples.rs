//! Which samples of a Workspace preparation are kept.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("samples_spec.rs");

/// What the Workspace already keeps about its preparation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct KeptSamples<'a> {
    pub operation_id: &'a str,
    pub request_sha256: &'a str,
    pub has_terminal: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleUse {
    /// Keep nothing of the sample.
    Drop,
    /// Keep it as the first sample, and also as the terminal one if it is terminal.
    First { terminal: bool },
    /// Add it as the terminal sample of the kept preparation.
    Terminal,
}

// Rule — The first sample is always kept. A terminal sample is added once, and only to the same operation and request.
#[cfg_attr(verus_keep_ghost, verus_spec(used => ensures prepare_sample_rule(kept, operation_id, request_sha256, terminal, used)))]
pub fn sample_use(
    kept: Option<KeptSamples<'_>>,
    operation_id: &str,
    request_sha256: &str,
    terminal: bool,
) -> SampleUse {
    let Some(kept) = kept else {
        return SampleUse::First { terminal };
    };
    if terminal
        && !kept.has_terminal
        && kept.operation_id == operation_id
        && kept.request_sha256 == request_sha256
    {
        SampleUse::Terminal
    } else {
        SampleUse::Drop
    }
}
