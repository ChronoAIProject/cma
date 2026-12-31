use crate::ledger_import_budget::import_metadata_rule;

verus! {

pub open spec fn retained_journal_order_rule(
    modified: (i64, i64), scope: u64, operation: &str, key: ((i64, i64), u64, &str),
) -> bool {
    &&& key.0 == modified
    &&& key.1 == scope
    &&& key.2 == operation
}

pub open spec fn retained_journal_history_rule(
    status: JournalStatus, has_authority: bool, history: RetainedHistory,
    next: Option<RetainedHistory>,
) -> bool {
    let needed_failure = status is Failed && !history.has_failure;
    &&& (next.is_some() <==> history.count != 256 || has_authority || needed_failure)
    &&& (next.is_some() ==> {
        let result = next.unwrap();
        &&& result.count <= 256 && result.count as int <= history.count as int + 1
        &&& (result.count == 256 || result.count as int == history.count as int + 1)
        &&& (result.has_failure <==> history.has_failure || status is Failed)
    })
}

pub open spec fn retained_index_charge_rule(
    metadata: usize, key: Seq<u8>, charged: Charge<usize>,
) -> bool {
    import_metadata_rule(metadata, key.len() as usize, 8_388_608, charged)
}

}
