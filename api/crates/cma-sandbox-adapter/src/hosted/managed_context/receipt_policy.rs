#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ManagedContextReceiptFields<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
    pub path: &'a str,
    pub session: &'a str,
    pub sequence: u64,
}

pub type ReceiptTuple<'a> = (
    &'static str,
    &'a str,
    &'a str,
    u64,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    u64,
);

/// Preserve the fixed format and the exact order of every borrowed identity field.
#[cfg_attr(verus_keep_ghost, verus_spec(encoded =>
    ensures managed_context_receipt_fields_rule(fields, encoded)
))]
pub fn receipt_fields(fields: ManagedContextReceiptFields<'_>) -> ReceiptTuple<'_> {
    (
        "managed-context-v1",
        fields.handle,
        fields.sandbox,
        fields.generation,
        fields.home,
        fields.boot,
        fields.path,
        fields.session,
        fields.sequence,
    )
}
