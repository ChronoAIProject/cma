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

}
