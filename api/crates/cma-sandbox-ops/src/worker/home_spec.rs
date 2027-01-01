verus! {
pub open spec fn home_observation_rule(observed_revision: u64, current_revision: u64, activity_current: bool, exact_preimage: bool, result: bool) -> bool {
    !result == (current_revision < observed_revision || !activity_current || !exact_preimage)
}

pub open spec fn cold_home_journal_rule(
    has_journal: bool, has_home: bool, route: ColdHomeJournal,
) -> bool {
    match route {
        ColdHomeJournal::Journaled => has_journal,
        ColdHomeJournal::Plain => has_home && !has_journal,
        ColdHomeJournal::ObserveCapability => !(has_journal || has_home),
    }
}

pub open spec fn cold_home_begin_result_rule(
    observed: ColdHomeWrite, route: Result<bool, ColdHomeWriteRefusal>,
) -> bool {
    &&& (route == Ok(true) <==> observed is Applied)
    &&& (route == Ok(false) <==> (observed is StaleFence || observed is Superseded))
    &&& (observed is StoreError ==> route == Err(ColdHomeWriteRefusal::Retry))
}

pub open spec fn cold_home_publish_result_rule(
    observed: ColdHomeWrite, result: Result<(), ColdHomeWriteRefusal>,
) -> bool {
    &&& (result == Ok(()) <==> observed is Applied)
    &&& (result == Err(ColdHomeWriteRefusal::CustodyLost) <==> observed is StaleFence)
    &&& ((observed is Superseded || observed is StoreError) ==> result == Err(ColdHomeWriteRefusal::Retry))
}

pub open spec fn cold_home_entry_rule<Runtime>(runtime: Option<&Runtime>, enter: bool) -> bool {
    enter <==> runtime is None
}

pub open spec fn cold_home_progress_release_rule<Release>(
    release: Option<&Release>, selected: Option<&Release>,
) -> bool {
    &&& (selected is None <==> release is None)
    &&& (release matches Some(supplied) ==> selected == Some(supplied))
}

pub open spec fn cold_home_recheck_budget_rule(
    lease_until: i64, deadline: i64, now: i64, remaining: Option<u64>,
) -> bool {
    let bound = if lease_until <= deadline { lease_until as int } else { deadline as int };
    let distance = bound - now as int;
    &&& (remaining is None <==> now > lease_until || now > deadline)
    &&& (remaining matches Some(ms) ==> ms as int <= i64::MAX as int
        && ms as int <= distance && (ms as int == distance || ms == i64::MAX as u64))
}

pub open spec fn cold_home_receipt_action_rule<Ack>(
    dispatch: ColdHomeStoreDispatch<Ack>, action: ColdHomeReceiptAction<Ack>,
) -> bool {
    &&& (action is FinishOriginal <==> dispatch is First)
    &&& (action is ReadObserved <==> dispatch is Observe)
    &&& (dispatch matches ColdHomeStoreDispatch::Accepted(ack) ==>
        action == ColdHomeReceiptAction::KeepAccepted(ack))
}

#[verifier::prophetic]
pub open spec fn accepted_home_needs_provider_check_rule<'a, Receipt, Equal: FnOnce(&'a Receipt, &'a Receipt) -> bool>(
    observed: Option<&'a Receipt>, accepted: &'a Receipt, equal: Equal, verify: bool,
) -> bool {
    &&& (observed is None ==> verify)
    &&& (observed matches Some(receipt) ==> equal.ensures((receipt, accepted), !verify))
}

pub open spec fn cold_home_progress_timestamp_rule(previous_order: Ordering, use_sample: bool) -> bool {
    &&& ((previous_order is Less || previous_order is Equal) ==> use_sample)
    &&& (previous_order is Greater ==> !use_sample)
}
}
