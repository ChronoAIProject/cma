verus! {

pub open spec fn inventory_equal_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> left[i] == right[i]
}

pub open spec fn inventory_first_difference(left: Seq<u8>, right: Seq<u8>, i: int) -> bool {
    0 <= i < left.len() && i < right.len()
        && inventory_equal_prefix(left, right, i) && left[i] != right[i]
}

pub open spec fn inventory_key_order_rule(left: Seq<u8>, right: Seq<u8>, precedes: bool) -> bool {
    precedes <==> {
        ||| left.len() < right.len() && inventory_equal_prefix(left, right, left.len() as int)
        ||| exists |i: int| #[trigger] inventory_first_difference(left, right, i) && left[i] < right[i]
    }
}

pub open spec fn inventory_turn_key_rule(key: Seq<u8>, prior: Option<&[u8]>, allowed: bool) -> bool {
    let namespace = seq![116u8, 117u8, 114u8, 110u8, 58u8];
    let turn_key = key.len() >= namespace.len()
        && inventory_equal_prefix(key, namespace, namespace.len() as int);
    allowed <==> turn_key && match prior {
        Some(previous) => inventory_key_order_rule(previous@, key, true),
        None => true,
    }
}

pub open spec fn inventory_agent_source_rule(
    present: bool, quarantined: bool, source: InventoryAgentSource,
) -> bool {
    match source {
        InventoryAgentSource::Missing => !present,
        InventoryAgentSource::Quarantined => present && quarantined,
        InventoryAgentSource::Decode => present && !quarantined,
    }
}

pub open spec fn inventory_scan_row_rule(settled: bool, previous: usize, next: InventoryScanRow) -> bool {
    match next {
        InventoryScanRow::ReadAgent => !settled,
        InventoryScanRow::Settled(count) => settled && count as int == previous as int + 1,
        InventoryScanRow::Limit => settled && previous == usize::MAX,
    }
}

pub open spec fn inventory_decimal_number_rule(unsigned: Option<u64>, result: Result<u64, ()>) -> bool {
    match result {
        Ok(units) => unsigned == Some(units),
        Err(()) => unsigned.is_none(),
    }
}

}
