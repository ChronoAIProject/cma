verus! {

pub open spec fn prepared_target_document_id_rule(lane: WarmPoolLane, id: &str) -> bool {
    &&& (lane is Agent <==> id@ == "target"@)
    &&& (lane is Machine <==> id@ == "machine-target"@)
}

}
