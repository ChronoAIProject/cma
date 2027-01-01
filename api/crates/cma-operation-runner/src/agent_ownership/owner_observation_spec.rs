verus! {

pub open spec fn remaining_lease_result(remaining_ms: Option<i64>, kept: Option<u64>) -> bool {
    &&& (kept is Some <==> remaining_ms is Some && remaining_ms->Some_0 >= 0)
    &&& (kept is Some ==> kept->Some_0 as int == remaining_ms->Some_0 as int)
}

pub open spec fn renewal_text_result(batch_owners: Option<usize>, text: RenewalText) -> bool {
    &&& (text.names_one_owner <==> batch_owners is None)
    &&& (batch_owners is None ==> text.operation@ == "renew"@
        && text.failure@ == "Agent ownership renewal failed"@)
    &&& (batch_owners is Some ==> text.operation@ == "renew_batch"@
        && text.failure@ == "Agent ownership batch renewal failed"@)
}

}
