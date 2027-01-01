verus! {

pub open spec fn revocation_debt_append_rule(
    before: Seq<SandboxRevokeDebt>, after: Seq<SandboxRevokeDebt>,
    provider_key_id: Seq<char>, queued_at: Seq<char>,
) -> bool {
    let recorded = exists|index: int| 0 <= index < before.len()
        && (#[trigger] before[index].provider_key_id)@ == provider_key_id;
    if recorded {
        after == before
    } else {
        &&& after.len() == before.len() + 1
        &&& after.take(before.len() as int) == before
        &&& after.last().provider_key_id@ == provider_key_id
        &&& after.last().queued_at@ == queued_at
    }
}

}
