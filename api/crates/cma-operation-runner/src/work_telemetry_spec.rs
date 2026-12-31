use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn cas_acquisition_outcome_result(outcome: AcquisitionCasOutcome, result: CasOutcome) -> bool {
    &&& (result is Applied <==> outcome is Applied)
    &&& (result is StaleFence <==> outcome is StaleFence)
    &&& (result is WriteConflict <==> outcome is WriteConflict)
    &&& (result is Unknown <==> outcome is Unknown)
    &&& (result is Other <==> outcome is Other)
}

pub open spec fn transaction_outcome_label_result(outcome: Option<TransactionOutcome>, result: &str) -> bool {
    &&& (result@ == "cancelled"@ <==> outcome is None)
    &&& (result@ == "committed"@ <==> outcome matches Some(TransactionOutcome::Committed))
    &&& (result@ == "reconciled"@ <==> outcome matches Some(TransactionOutcome::ConfirmedByReadback))
    &&& (result@ == "refused"@ <==> outcome matches Some(TransactionOutcome::Refused))
    &&& (result@ == "aborted"@ <==> outcome matches Some(TransactionOutcome::Aborted))
    &&& (result@ == "unconfirmed"@ <==> outcome matches Some(TransactionOutcome::Unconfirmed))
}

pub open spec fn transaction_external_call_count_result(count: u64, result: u64) -> bool {
    result as int == if count < u64::MAX { count as int + 1 } else { u64::MAX as int }
}

pub open spec fn admission_outcome_label_result(outcome: AdmissionOutcome, result: &str) -> bool {
    &&& (outcome is Cancelled ==> result@ == "cancelled"@)
    &&& (outcome is Confirmed ==> result@ == "confirmed"@)
    &&& (outcome is Created ==> result@ == "created"@)
    &&& (outcome is Existing ==> result@ == "existing"@)
    &&& (outcome is Unconfirmed ==> result@ == "unconfirmed"@)
    &&& (outcome matches AdmissionOutcome::Rejected(code) ==> result@ == code@)
}

}
