verus! {

pub open spec fn credential_issuance_mint_rule(prefixed_uuid: Option<bool>, digest: bool, valid: bool) -> bool {
    valid == (prefixed_uuid == Some(true) || digest)
}

pub open spec fn retired_credential_id_rule(sandbox: &str, suffix: &str, id: Seq<char>) -> bool {
    id == sandbox@ + ":"@ + suffix@
}

pub open spec fn retired_credential_lookup_rule(
    sandbox: &str, key: &str, sealed_generation: Option<u64>, lookup: RetiredCredentialLookup<'_>,
) -> bool {
    lookup == match sealed_generation {
        Some(generation) => RetiredCredentialLookup::KeyOrGeneration { sandbox, key, generation },
        None => RetiredCredentialLookup::Key { sandbox, key },
    }
}

pub open spec fn retired_credential_row_rule(
    row: &RetiredCredentialRow<'_>, sandbox: &str, owner: &str, id: &str, matches: bool,
) -> bool {
    matches == (row.schema == 1
        && row.sandbox@ == sandbox@
        && row.owner@ == owner@
        && row.id@ == id@
        && row.key_valid)
}

pub open spec fn retired_credential_generation_rule(stored: i64, generation: Option<u64>) -> bool {
    match generation {
        Some(value) => value as int == stored as int && 0 < stored,
        None => stored <= 0,
    }
}

pub open spec fn retired_credential_source_rule(managed: bool, route_valid: Option<bool>, allowed: bool) -> bool {
    allowed == (managed && route_valid != Some(false))
}

pub open spec fn retired_credential_row_allowed_rule(
    row: &RetiredCredentialRow<'_>, sandbox: &str, owner: &str, id: &str,
    managed: bool, route_valid: Option<bool>, matches: bool,
) -> bool {
    matches <==> retired_credential_row_rule(row, sandbox, owner, id, true)
        && retired_credential_source_rule(managed, route_valid, true)
}

pub open spec fn retired_credential_connection_rule(
    expected: Option<&str>, stored: Option<&str>, matches: bool,
) -> bool {
    matches == (expected is None
        || (stored is Some && stored->Some_0@ == expected->Some_0@))
}

pub open spec fn retired_credential_material_rule(
    another: bool, stored_key: &str, key: &str, stored_generation: u64, generation: Option<u64>,
    connection: bool, matches: bool,
) -> bool {
    matches == (!another
        && stored_key@ == key@
        && generation == Some(stored_generation)
        && connection)
}

pub open spec fn retired_credential_revocation_rule(
    another: bool, qualified: bool, stored_key: &str, key: &str, generation: Option<u64>, matches: bool,
) -> bool {
    matches == (!another
        && qualified
        && stored_key@ == key@
        && generation is Some)
}

pub open spec fn retired_credential_delete_rule(deleted_rows: u64, applied: bool) -> bool {
    applied == (deleted_rows == 1)
}

}
