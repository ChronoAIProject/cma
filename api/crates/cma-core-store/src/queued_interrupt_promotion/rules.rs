#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Sidecar<R, B> {
    Plain,
    Check(R, B),
    Conflict,
}

// Rule — Only matching request and sidecar presence may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_promotion_sidecar_rule(request, retained, result)))]
pub fn sidecar<R, B>(request: Option<R>, retained: Option<B>) -> Sidecar<R, B> {
    match (request, retained) {
        (None, None) => Sidecar::Plain,
        (Some(request), Some(saved)) => Sidecar::Check(request, saved),
        _ => Sidecar::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub response: &'a str,
    pub command: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedSource<'a>(pub Source<'a>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedSource<'a>(pub Source<'a>);

// Rule — The retained promotion must identify the same source response, command and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_promotion_identity_rule(expected, retained, result)))]
pub fn source_identity(expected: ExpectedSource<'_>, retained: RetainedSource<'_>) -> bool {
    expected.0.response == retained.0.response
        && expected.0.command == retained.0.command
        && expected.0.revision == retained.0.revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SourceRead<T> {
    Retained(T),
    Fresh(T),
    MissingRetained,
    MissingFresh,
}

// Rule — An absent source corrupts a retained promotion and refuses a fresh one as missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_promotion_source_rule(read, retained, result)))]
pub fn source_read<T>(read: Option<T>, retained: bool) -> SourceRead<T> {
    match (read, retained) {
        (Some(row), true) => SourceRead::Retained(row),
        (Some(row), false) => SourceRead::Fresh(row),
        (None, true) => SourceRead::MissingRetained,
        (None, false) => SourceRead::MissingFresh,
    }
}
