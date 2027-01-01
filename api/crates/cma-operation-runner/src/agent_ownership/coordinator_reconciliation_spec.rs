verus! {

pub open spec fn reconciliation_skips_result(skipped: u32, allowed: bool) -> bool {
    !allowed <==> skipped > 0
}

pub open spec fn reconciliation_page_plan_result<Page>(
    ready: bool, candidates_empty: Option<bool>, supplied: Option<Page>,
    result: ReconciliationPage<Page>,
) -> bool {
    let accepted = ready && candidates_empty == Some(false);
    &&& (result is Skip <==> !ready || candidates_empty == Some(true))
    &&& (result is CollectCandidates <==> ready && candidates_empty is None)
    &&& (result is ReadOwners <==> accepted && supplied is None)
    &&& (result matches ReconciliationPage::UseSupplied(page) ==> accepted && supplied == Some(page))
}

pub open spec fn reconciliation_read_page_result<Page, Error>(
    reply: Option<Result<Page, Error>>, result: Option<Page>,
) -> bool {
    &&& (result is Some <==> reply matches Some(Ok(_)))
    &&& (result matches Some(page) ==> reply == Some(Ok(page)))
}

pub open spec fn reconciliation_deferral_result<Deadline>(
    deadline: Option<Deadline>, remaining_ns: Option<i128>, ready: Option<bool>,
    has_slot: Option<bool>, result: ReconciliationDeferral<Deadline>,
) -> bool {
    let live = deadline is Some && (remaining_ns matches Some(remaining) && remaining > 0);
    let expired = remaining_ns matches Some(remaining) && remaining <= 0;
    &&& (result is Skip <==> deadline is None || expired
        || (live && (ready == Some(false) || (ready == Some(true) && has_slot == Some(true)))))
    &&& (result is SampleSpan <==> deadline is Some && remaining_ns is None)
    &&& (result matches ReconciliationDeferral::SampleSpan(sampled) ==> deadline == Some(sampled))
    &&& (result is ReadReadiness <==> live && ready is None)
    &&& (result is ReadTrackedSlot <==> live && ready == Some(true) && has_slot is None)
    &&& (result matches ReconciliationDeferral::DeferUntil(until) ==>
        live && ready == Some(true) && has_slot == Some(false) && deadline == Some(until))
}

pub open spec fn reconciliation_observed_result(serving: bool, skipped: u32, holds: bool) -> bool {
    holds <==> serving && skipped == 0
}

}
