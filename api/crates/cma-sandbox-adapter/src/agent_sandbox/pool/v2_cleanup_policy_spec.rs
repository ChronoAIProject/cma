verus! {

pub open spec fn aborted_value_equal(value: Option<&str>, expected: &str) -> bool {
    match value { Some(value) => value@ == expected@, None => false }
}

pub open spec fn aborted_value_matches_rule(value: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> aborted_value_equal(value, expected)
}

pub open spec fn aborted_optional_uid_equal(expected: Option<&str>, actual: &str) -> bool {
    match expected { Some(expected) => expected@ == actual@, None => true }
}

pub open spec fn aborted_optional_uid_matches_rule(expected: Option<&str>, actual: &str, result: bool) -> bool {
    result <==> aborted_optional_uid_equal(expected, actual)
}

pub open spec fn aborted_retirement_route_rule(
    namespace: Option<&str>, owner: Option<&str>, expected_namespace: &str, expected_owner: &str,
    uid: Option<&str>, expected_uid: Option<&str>, kind: Option<&str>, expected_kind: &str,
    digest: Option<&str>, expected_digest: &str, result: RetirementOwnership,
) -> bool {
    let scope = aborted_value_equal(namespace, expected_namespace) && aborted_value_equal(owner, expected_owner);
    let same_uid = match expected_uid { Some(expected) => aborted_value_equal(uid, expected), None => true };
    let definition = aborted_value_equal(kind, expected_kind) && aborted_value_equal(digest, expected_digest);
    match result {
        RetirementOwnership::Foreign => !scope,
        RetirementOwnership::UidChanged => scope && !same_uid,
        RetirementOwnership::DefinitionChanged => scope && same_uid && !definition,
        RetirementOwnership::Original => scope && same_uid && definition,
    }
}

pub open spec fn aborted_claim_identity_rule(
    namespace: Option<&str>, owner: Option<&str>, key: Option<&str>,
    expected_namespace: &str, expected_owner: &str, expected_key: &str, result: bool,
) -> bool {
    result <==> aborted_value_equal(namespace, expected_namespace)
        && aborted_value_equal(owner, expected_owner) && aborted_value_equal(key, expected_key)
}

pub open spec fn aborted_member_matches_rule(
    expected_member: Option<&str>, member: &str, expected_claim: Option<&str>, owner: Option<&str>,
    result: bool,
) -> bool {
    result <==> aborted_value_equal(expected_member, member) || match owner {
        Some(owner) => aborted_value_equal(expected_claim, owner) && aborted_optional_uid_equal(expected_member, member),
        None => false,
    }
}

pub open spec fn aborted_pod_matches_rule(member: Option<&str>, owner: &str, result: bool) -> bool {
    result <==> aborted_value_equal(member, owner)
}

pub open spec fn aborted_conflicting_member_rule(
    recorded_member: Option<&str>, qualified: bool, result: bool,
) -> bool {
    result <==> recorded_member is None && !qualified
}

pub open spec fn aborted_pvc_matches_rule(
    expected_volume: Option<&str>, volume: &str, expected_member: Option<&str>,
    owner: Option<&str>, result: bool,
) -> bool {
    result <==> aborted_value_equal(expected_volume, volume) || match owner {
        Some(owner) => aborted_optional_uid_equal(expected_volume, volume)
            && aborted_value_equal(expected_member, owner),
        None => false,
    }
}

pub open spec fn aborted_unlinked_descendants_rule(
    member: Option<&str>, volume: Option<&str>, pod_owner: Option<Option<&str>>,
    volume_owner: Option<Option<&str>>, result: bool,
) -> bool {
    let unlinked_pod = match pod_owner {
        None => false,
        Some(owner) => member is None || owner is None,
    };
    let unlinked_volume = volume is None && match volume_owner {
        None => false,
        Some(None) => true,
        Some(Some(owner)) => !aborted_value_equal(member, owner),
    };
    result <==> unlinked_pod || unlinked_volume
}

pub open spec fn aborted_pvc_needs_delete_rule(owner_count: usize, deleting: bool, result: bool) -> bool {
    result <==> owner_count == 0 && !deleting
}

pub open spec fn aborted_volume_observation_matches_rule(
    owner: Option<&str>, member: &str, recorded_volume: Option<&str>, observed_volume: &str,
    result: bool,
) -> bool {
    result <==> aborted_value_equal(owner, member) || aborted_value_equal(recorded_volume, observed_volume)
}

pub open spec fn aborted_checkpoint_field_eq(previous: Option<&str>, next: Option<&str>) -> bool {
    match (previous, next) {
        (Some(previous), Some(next)) => previous@ == next@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn aborted_checkpoint_field_rule(
    previous: Option<&str>, next: Option<&str>, result: bool,
) -> bool {
    result <==> aborted_checkpoint_field_eq(previous, next)
}

pub open spec fn aborted_cleanup_action_rule(
    previous: AbortedCheckpointFields<'_>, next: AbortedCheckpointFields<'_>,
    delete_permitted: bool, result: AbortedCleanupAction,
) -> bool {
    let same = aborted_checkpoint_field_eq(previous.claim, next.claim)
        && aborted_checkpoint_field_eq(previous.member_name, next.member_name)
        && aborted_checkpoint_field_eq(previous.member_uid, next.member_uid)
        && aborted_checkpoint_field_eq(previous.volume, next.volume);
    match result {
        AbortedCleanupAction::Checkpoint => !same,
        AbortedCleanupAction::Wait => same && !delete_permitted,
        AbortedCleanupAction::Delete => same && delete_permitted,
    }
}

pub open spec fn aborted_delete_action_rule(
    success: bool, status: Option<u16>, result: AbortedDeleteAction,
) -> bool {
    match result {
        AbortedDeleteAction::Wait => success,
        AbortedDeleteAction::Absent => !success && status == Some(404),
        AbortedDeleteAction::Retry => !success && status == Some(412),
        AbortedDeleteAction::ProviderError => !success && status != Some(404) && status != Some(412),
    }
}

pub open spec fn aborted_owner_ref_matches_rule(
    api: &str, kind: &str, name: &str, uid: &str,
    expected_api: &str, expected_kind: &str, expected_name: &str, result: bool,
) -> bool {
    result <==> api@ == expected_api@ && kind@ == expected_kind@ && name@ == expected_name@ && uid@.len() > 0
}

pub open spec fn aborted_owner_ref_at(
    row: (&str, &str, &str, &str), api: &str, kind: &str, name: &str,
) -> bool {
    row.0@ == api@ && row.1@ == kind@ && row.2@ == name@ && row.3@.len() > 0
}

pub open spec fn aborted_owner_prefix_excluded(
    owners: Seq<(&str, &str, &str, &str)>, api: &str, kind: &str, name: &str, end: int,
) -> bool {
    forall|i: int| 0 <= i < end ==> {
        let row = #[trigger] owners[i];
        !aborted_owner_ref_at(row, api, kind, name)
    }
}

pub open spec fn aborted_first_owner_rule(
    owners: Seq<(&str, &str, &str, &str)>, api: &str, kind: &str, name: &str, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < owners.len() && {
            let row = owners[index as int];
            aborted_owner_ref_at(row, api, kind, name)
                && aborted_owner_prefix_excluded(owners, api, kind, name, index as int)
        },
        None => aborted_owner_prefix_excluded(owners, api, kind, name, owners.len() as int),
    }
}

}
