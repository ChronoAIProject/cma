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
}
