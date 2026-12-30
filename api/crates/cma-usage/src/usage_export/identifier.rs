#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identifier_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct KeyScope<'a> {
    pub resource_id: &'a str,
    pub operation_id: &'a str,
    pub revision: u64,
}

/// Opening keys survive later events. Usage and fact keys belong to one event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    key_scopes_rule(stream, epoch, first_revision, transaction, source_revision, result)
))]
pub fn key_scopes<'a>(
    stream: &'a str,
    epoch: &'a str,
    first_revision: u64,
    transaction: &'a str,
    source_revision: u64,
) -> (KeyScope<'a>, KeyScope<'a>) {
    let opening = KeyScope {
        resource_id: stream,
        operation_id: epoch,
        revision: first_revision,
    };
    let window = KeyScope {
        resource_id: stream,
        operation_id: transaction,
        revision: source_revision,
    };
    (opening, window)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AllocatedIdKind {
    Opening,
    Usage(u64),
    Fact(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_target_rule(kind, result)))]
pub fn key_target(kind: AllocatedIdKind) -> (&'static str, Option<u64>) {
    match kind {
        AllocatedIdKind::Opening => ("allocated-opening", None),
        AllocatedIdKind::Usage(part) => ("allocated-usage", Some(part)),
        AllocatedIdKind::Fact(part) => ("allocated-fact", Some(part)),
    }
}
