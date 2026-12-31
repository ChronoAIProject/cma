verus! {

pub open spec fn settlement_phase_rule(dispatched: bool, phase: &str) -> bool {
    (dispatched && phase@ == "draining"@) || (!dispatched && phase@ == "pending"@)
}

pub open spec fn completion_authority_rule(
    abort_phase: Option<&'static str>, observed_barrier: Option<Option<&str>>,
    expected: Result<Option<&'static str>>,
) -> bool {
    let settled = observed_barrier is Some
        && (observed_barrier->0) is Some
        && ((observed_barrier->0)->0)@ == "settled"@;
    expected == if abort_phase is Some || observed_barrier is None || settled {
        Ok(abort_phase)
    } else {
        Err("destructive index operation is unsettled; stop its client and reconcile server effects before reviewed forward recovery")
    }
}

pub open spec fn completion_receipt_rule(outcome: Result<i64>, receipt: CompletionReceipt) -> bool {
    match outcome {
        Ok(value) => receipt.status@ == "completed"@ && receipt.changed == Some(value) && receipt.reason is None,
        Err(reason) => receipt.status@ == "failed"@ && receipt.changed is None && receipt.reason == Some(reason),
    }
}

} // verus!
