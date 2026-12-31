verus! {

pub open spec fn expiry_page_enabled(buckets: usize, limit: u16, result: bool) -> bool {
    result <==> buckets > 0 && limit > 0
}

pub open spec fn expiry_scan_wraps(examined: u16, limit: u16, result: bool) -> bool {
    !result <==> limit <= examined
}

pub open spec fn expiry_settlement_counted(applied: Option<OutboxStatus>, result: bool) -> bool {
    result <==> applied == Some(OutboxStatus::Settled)
}

pub open spec fn expiry_stage_gate(check: ExpiryStageCheck, result: bool) -> bool {
    result <==> match check {
        ExpiryStageCheck::CurrentShard(current) => current,
        ExpiryStageCheck::ExactWrite(matched) => matched != 0 && matched <= 1,
    }
}

pub open spec fn expiry_receipt_gate(check: ExpiryReceiptCheck, result: bool) -> bool {
    result <==> match check {
        ExpiryReceiptCheck::Debt { credential, parked } => credential && parked,
        ExpiryReceiptCheck::Hold { fields, reauthorization, time_present } =>
            fields == 2 && reauthorization && time_present,
        ExpiryReceiptCheck::SealedParent(sealed) => sealed,
        ExpiryReceiptCheck::LinkedGuard(linked) => linked != Some(false),
    }
}

}
