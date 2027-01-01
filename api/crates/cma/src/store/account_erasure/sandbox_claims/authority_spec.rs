verus! {

pub open spec fn erasure_claim_request_rule(
    operation: Option<Option<&str>>, existing_claim: bool, request: ClaimRequest,
) -> bool {
    &&& (request is Skip) == (operation is None && !existing_claim)
    &&& (request is Wait) == (operation is None && existing_claim)
    &&& (request is Missing) == (operation == Some(None))
    &&& (request is Read) == (operation matches Some(Some(_)))
    &&& match request {
        ClaimRequest::Read(id) => operation matches Some(Some(expected)) && id@ == expected@,
        _ => true,
    }
}

pub open spec fn erasure_claim_receipt_rule(
    expected: &str, subject: &str, retained: Option<ClaimReceipt>, allowed: bool,
) -> bool {
    allowed <==> (retained matches Some(record)
        && record.deletion@ == expected@
        && (record.subject matches Some(owner) && owner@ == subject@)
        && record.running && record.erasing_records)
}

pub open spec fn erasure_claim_write_rule(
    matched: u64, present: Option<bool>, action: ClaimWriteAction,
) -> bool {
    &&& (action is ReadBack) == (matched == 1 && present is None)
    &&& (action is Confirmed) == (matched == 1 && present == Some(true))
    &&& (action is Wait) == (matched != 1 || present == Some(false))
}

pub open spec fn erasure_sandbox_quota_rule(
    evidence: &QuotaEvidence, verified: Option<bool>, next: SandboxDeleteStage,
) -> bool {
    let required = evidence.retirement_lease || evidence.slot_released
         || evidence.receipt_present || evidence.origin_present;
    match next {
        SandboxDeleteStage::ReadQuotaReceipt => required && verified is None,
        SandboxDeleteStage::CheckOwner => !required || verified == Some(true),
        SandboxDeleteStage::Hold => required && verified == Some(false),
    }
}

pub open spec fn erasure_sandbox_owner_debts_rule(
    first: bool, closed: Option<bool>, next: OwnerDebtStage,
) -> bool {
    match next {
        OwnerDebtStage::Read => first && closed is None,
        OwnerDebtStage::Qualify => !first || closed == Some(true),
        OwnerDebtStage::Hold => first && closed == Some(false),
    }
}

pub open spec fn erasure_sandbox_page_end_rule<E>(page: Result<SandboxPage, E>, end: SandboxPageEnd<E>) -> bool {
    match page {
        Ok(SandboxPage::Removed(count)) => end matches SandboxPageEnd::Commit(exact) && exact == count,
        Ok(SandboxPage::Deferred) => end matches SandboxPageEnd::Commit(exact) && exact == 0,
        Ok(SandboxPage::Blocked) => end matches SandboxPageEnd::Abort(Ok(exact)) && exact == 0,
        Err(error) => end matches SandboxPageEnd::Abort(Err(original)) && original == error,
    }
}

}
