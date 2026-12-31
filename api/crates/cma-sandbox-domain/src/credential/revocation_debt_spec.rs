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

pub open spec fn live_credential_publication_rule(
    current_before: &Option<SandboxCredentialAuthority>,
    pending_before: &Option<SandboxCredentialAuthority>,
    debts_before: Seq<SandboxRevokeDebt>,
    updated_before: Seq<char>,
    revision_before: u64,
    current_after: &Option<SandboxCredentialAuthority>,
    pending_after: &Option<SandboxCredentialAuthority>,
    debts_after: Seq<SandboxRevokeDebt>,
    updated_after: Seq<char>,
    revision_after: u64,
    previous_key: Seq<char>,
    at: Seq<char>,
    applied: bool,
) -> bool {
    &&& applied == (revision_before < u64::MAX)
    &&& if applied {
        &&& current_after == pending_before
        &&& pending_after is None
        &&& updated_after == at
        &&& revision_after as int == revision_before as int + 1
        &&& revocation_debt_append_rule(debts_before, debts_after, previous_key, at)
    } else {
        &&& current_after == current_before
        &&& pending_after == pending_before
        &&& debts_after == debts_before
        &&& updated_after == updated_before
        &&& revision_after == revision_before
    }
}

pub open spec fn revive_credential_publication_rule(
    current_before: &Option<SandboxCredentialAuthority>,
    generation_before: u64,
    delivered_before: bool,
    debts_before: Seq<SandboxRevokeDebt>,
    current_after: &Option<SandboxCredentialAuthority>,
    generation_after: u64,
    delivered_after: bool,
    debts_after: Seq<SandboxRevokeDebt>,
    replacement: SandboxCredentialAuthority,
    at: Seq<char>,
    applied: bool,
) -> bool {
    let duplicate = current_before is Some
        && current_before->Some_0.provider_key_id@ == replacement.provider_key_id@;
    &&& applied == !duplicate
    &&& if applied {
        &&& *current_after == Some(replacement)
        &&& generation_after == replacement.generation
        &&& delivered_after
        &&& match current_before {
            Some(previous) => revocation_debt_append_rule(
                debts_before, debts_after, previous.provider_key_id@, at,
            ),
            None => debts_after == debts_before,
        }
    } else {
        &&& current_after == current_before
        &&& generation_after == generation_before
        &&& delivered_after == delivered_before
        &&& debts_after == debts_before
    }
}

}
