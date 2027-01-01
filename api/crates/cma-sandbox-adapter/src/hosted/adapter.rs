//! Hosted adapter refusals. The control plane owns the public error type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Rejected(&'static str),
    Unsupported(&'static str),
    Unavailable(&'static str),
}

// formal: core — Preserve both original mutation identity fields. | exchange_policy::mutation_receipt_matches
pub(super) fn mutation_receipt<E: From<Refusal>>(
    expected_fence: u64,
    expected_id: &str,
    actual_fence: u64,
    actual_id: &str,
) -> Result<(), E> {
    if super::exchange_policy::mutation_receipt_matches(
        (expected_fence, expected_id),
        (actual_fence, actual_id),
    ) {
        Ok(())
    } else {
        Err(
            Refusal::Rejected("runtime receipt changed mutation authority or operation identity")
                .into(),
        )
    }
}

// formal: core — Check the exact count and every command position and exit status. | reply_policy::hosted_command_receipts_match
pub(super) fn command_receipts<E: From<Refusal>>(
    receipts: &[cma_runtime_wire::CommandReceipt],
    expected: usize,
) -> Result<(), E> {
    if super::reply_policy::hosted_command_receipts_match(receipts, expected) {
        Ok(())
    } else {
        Err(Refusal::Rejected("runtime returned an invalid command receipt").into())
    }
}
