use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn provider_bot_owner_rule(
    owner: &ResourceOwner, kind: Option<&str>, organization: Option<&str>,
    permitted: Option<bool>, accepted: bool,
) -> bool {
    let personal = owner is Person && (kind matches Some(name) && name@ == "personal"@);
    let own_organization = owner matches ResourceOwner::Organization { subject }
        && (kind matches Some(name) && name@ == "org"@)
        && (organization matches Some(observed) && observed@ == subject.0@);
    accepted <==> (personal || (own_organization && permitted != Some(false)))
}


pub open spec fn bot_service_listing_rule(
    requested: usize, count: usize, total: Option<usize>, accepted: bool,
) -> bool {
    !accepted <==> requested == 0 || count > 1000 || (total is Some && total != Some(count))
}

pub open spec fn bot_row_matches(
    owner: &ResourceOwner, requested: &str, row: &BotServiceView,
) -> bool {
    let source = provider_bot_owner_rule(owner, row.kind, row.organization, row.allowed, true);
    let named = row.id@ == requested@ || (row.slug matches Some(slug) && slug@ == requested@);
    source && named
}

pub open spec fn bot_service_matches_rule(
    owner: &ResourceOwner, requested: &str, row: &BotServiceView, matches: bool,
) -> bool {
    matches <==> bot_row_matches(owner, requested, row)
}

pub open spec fn eligible_bot_row(
    owner: &ResourceOwner, requested: &str, rows: Seq<BotServiceView>, index: int,
) -> bool {
    &&& 0 <= index < rows.len()
    &&& bot_row_matches(owner, requested, &rows[index])
    &&& rows[index].active
    &&& crate::rules::provider_key_id_rule(rows[index].id.spec_bytes())
    &&& forall|i: int| 0 <= i < rows.len() && bot_row_matches(owner, requested, #[trigger] &rows[i])
        ==> i == index
}

pub open spec fn bot_service_selection_rule(
    owner: &ResourceOwner, requested: &str, rows: Seq<BotServiceView>, result: Option<&str>,
) -> bool {
    match result {
        None => !(exists|i: int| eligible_bot_row(owner, requested, rows, i)),
        Some(id) => exists|i: int| eligible_bot_row(owner, requested, rows, i)
            && id@ == rows[i].id@,
    }
}


pub open spec fn nonzero_grant_hex(byte: u8) -> bool {
    49 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn provider_grant_identifier_rule(bytes: Seq<u8>, accepted: bool) -> bool {
    accepted <==> (exists|i: int| 0 <= i < bytes.len() && nonzero_grant_hex(#[trigger] bytes[i]))
}

pub open spec fn provider_grant_id_unseen_rule(id: &str, previous: Seq<&str>, accepted: bool) -> bool {
    !accepted <==> (exists|i: int| 0 <= i < previous.len() && #[trigger] previous[i]@ == id@)
}


pub open spec fn issued_key_metadata_rule(
    id: &str, value: &str, scopes: &str, state_version: i64, accepted: bool,
) -> bool {
    accepted <==> state_version >= 1 && scopes@ == "proxy read"@
        && cma_types::resource_access::has_non_whitespace(value@)
        && crate::rules::provider_key_id_rule(id.spec_bytes())
}

pub open spec fn issued_grant_ids_at(expected: Seq<&str>, returned: Seq<&str>, index: int) -> bool {
    expected[index]@ =~= returned[index]@
}

pub open spec fn issued_grant_ids_rule(
    expected: Option<&[&str]>, returned: Option<&[&str]>, matches: bool,
) -> bool {
    let identical = match (expected, returned) {
        (Some(left), Some(right)) => left@.len() == right@.len()
            && !(exists|i: int| 0 <= i < left@.len() && !#[trigger] issued_grant_ids_at(left@, right@, i)),
        _ => false,
    };
    matches <==> identical
}

pub open spec fn issued_grant_flags_rule(
    all_services: bool, all_nodes: bool, auto_connected: bool, accepted: bool,
) -> bool {
    !accepted <==> (all_services || all_nodes || auto_connected)
}

pub open spec fn provider_grant_digest_fields_rule(
    scopes: &str, services: &[&str], nodes: &[&str], all_services: bool, all_nodes: bool,
    fields: ProviderGrantDigestFields,
) -> bool {
    &&& fields.scopes@ == scopes@
    &&& fields.id_lists@[0]@ == services@
    &&& fields.id_lists@[1]@ == nodes@
    &&& fields.flags@[0] == (if all_services { 1u8 } else { 0u8 })
    &&& fields.flags@[1] == (if all_nodes { 1u8 } else { 0u8 })
}


pub open spec fn approval_first_service(rows: Seq<ApprovalService>, id: &str, index: int) -> bool {
    &&& 0 <= index < rows.len()
    &&& rows[index].id@ == id@
    &&& forall|i: int| 0 <= i < index ==> #[trigger] rows[i].id@ != id@
}

pub open spec fn approval_service_grant_rule(
    id: &str, owner_id: &str, owner_kind: &str,
    rows: Seq<ApprovalService>, grant: Option<ApprovalGrant>,
) -> bool {
    match grant {
        None => !(exists|i: int| 0 <= i < rows.len() && #[trigger] rows[i].id@ == id@),
        Some(grant) => exists|i: int| approval_first_service(rows, id, i)
            && grant.owned == (rows[i].owner_id@ == owner_id@ && rows[i].owner_kind@ == owner_kind@)
            && grant.automatic == rows[i].automatic
            && match rows[i].route_nodes {
                Some(nodes) => grant.nodes@ == nodes@,
                None => grant.nodes@.len() == 0,
            },
    }
}

pub open spec fn approval_id_present(ids: Seq<String>, id: Seq<char>) -> bool {
    exists|i: int| 0 <= i < ids.len() && #[trigger] ids[i]@ == id
}

pub open spec fn approval_key_coverage_rule(
    limits: &ApprovalKeyLimits, id: &str, grant: &ApprovalGrant, accepted: bool,
) -> bool {
    let service = approval_id_present(limits.service_ids@, id@)
        || (grant.owned && (limits.all_services || (grant.automatic && limits.auto_connected)));
    let nodes = limits.all_nodes || forall|i: int| 0 <= i < grant.nodes@.len()
        ==> approval_id_present(limits.node_ids@, #[trigger] grant.nodes@[i]@);
    accepted <==> service && nodes
}


pub open spec fn exact_scope_id_list_rule(ids: Seq<String>, accepted: bool) -> bool {
    accepted <==> ids.len() <= 1000 && forall|i: int| 0 <= i < ids.len()
        ==> crate::rules::provider_key_id_rule(vstd::utf8::encode_utf8(#[trigger] ids[i]@))
}

pub open spec fn exact_scope_id_count_rule(rows: usize, distinct: usize, accepted: bool) -> bool {
    !accepted <==> rows < distinct || distinct < rows
}

pub open spec fn provided_key_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95 || byte == 45
}

pub open spec fn provided_key_suffix(value: Seq<u8>, prefix: Seq<u8>) -> bool {
    &&& prefix.is_prefix_of(value)
    &&& prefix.len() + 16 <= value.len() <= prefix.len() + 128
    &&& forall|i: int| prefix.len() <= i < value.len() ==> provided_key_byte(#[trigger] value[i])
}

pub open spec fn provided_key_rule(value: Seq<u8>, accepted: bool) -> bool {
    let current = seq![b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'];
    let legacy = seq![b'n', b'y', b'x', b'_'];
    accepted <==> provided_key_suffix(value, current) || provided_key_suffix(value, legacy)
}

pub open spec fn retirement_receipt_rule(
    receipt: &RetirementReceiptView, operation: &str, owner: &str, digest: &str,
    accepted: bool,
) -> bool {
    let terminal = match receipt.key {
        None => !receipt.revoked,
        Some(key) => receipt.revoked && crate::rules::provider_key_id_rule(key.spec_bytes()),
    };
    accepted <==> terminal && receipt.revision >= 1
        && crate::rules::provider_key_id_rule(receipt.id.spec_bytes())
        && receipt.operation@ == operation@ && receipt.owner@ == owner@ && receipt.digest@ == digest@
}


pub open spec fn approving_key_identity_rule(
    key: &ApprovingKeyView, requested: &str, accepted: bool,
) -> bool {
    let personal = key.source matches Some((fields, Some(tag)))
        && fields == 1 && tag@ == "personal"@;
    let proxy = exists|i: int| 0 <= i < key.scopes@.len() && #[trigger] key.scopes@[i]@ == "proxy"@;
    accepted <==> personal && proxy && key.revision >= 1
        && key.active && key.purpose@ == "general"@ && key.id@ == requested@
}

pub open spec fn approving_key_expiry_rule(remaining: Option<Option<u128>>, live: bool) -> bool {
    live <==> remaining is None || (remaining matches Some(Some(nanos)) && nanos >= 1)
}

}
