verus! {

pub open spec fn cleanup_bound_member_rule(
    assigned: Option<&str>, name: &str, home_recorded: bool, result: bool,
) -> bool {
    result <==> home_recorded && match assigned {
        Some(assigned) => assigned@ == name@,
        None => false,
    }
}

pub open spec fn cleanup_bound_members_prefix(
    assigned: Option<&str>, members: Seq<(&str, bool)>, end: int,
) -> bool {
    exists|i: int| 0 <= i < end && {
        let member = #[trigger] members[i];
        cleanup_bound_member_rule(assigned, member.0, member.1, true)
    }
}

pub open spec fn cleanup_bound_members_rule(
    assigned: Option<&str>, members: Seq<(&str, bool)>, result: bool,
) -> bool {
    result <==> cleanup_bound_members_prefix(assigned, members, members.len() as int)
}

pub open spec fn cleanup_pod_metadata_rule(
    namespace: Option<&str>, expected: &str, uid: Option<&str>, name: &str, result: bool,
) -> bool {
    result <==> name@.len() > 0 && match (namespace, uid) {
        (Some(namespace), Some(uid)) => namespace@ == expected@ && uid@.len() > 0,
        _ => false,
    }
}

pub open spec fn cleanup_initial_bookmark_rule(
    annotation: Option<&str>, version: &str, result: bool,
) -> bool {
    result <==> version@.len() > 0 && version@ != "0"@ && match annotation {
        Some(annotation) => annotation@ == "true"@,
        None => false,
    }
}

pub open spec fn cleanup_foreign_orphan_rule(
    owner_count: usize, controller: Option<bool>, pod_name: &str, owner_name: &str,
    cold: bool, pool: bool, result: bool,
) -> bool {
    result <==> (cold || pool) && pod_name@ == owner_name@
        && controller == Some(true) && owner_count == 1
}

pub open spec fn cleanup_parent_matches_rule(
    namespace: Option<&str>, expected_namespace: &str, name: &str, uid: Option<&str>,
    expected_name: &str, expected_uid: &str, result: bool,
) -> bool {
    result <==> name@ == expected_name@ && match (namespace, uid) {
        (Some(namespace), Some(uid)) => namespace@ == expected_namespace@ && uid@ == expected_uid@,
        _ => false,
    }
}

pub open spec fn cleanup_foreign_claim_rule(
    name: &str, uid: &str, retained_name: &str, retained_uid: &str, result: bool,
) -> bool {
    result <==> name@ != retained_name@ && uid@ != retained_uid@
}

pub open spec fn cleanup_hex_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn cleanup_hex_rule(bytes: Seq<u8>, len: usize, result: bool) -> bool {
    result <==> bytes.len() == len
        && (forall |i: int| 0 <= i < bytes.len() ==> cleanup_hex_byte(#[trigger] bytes[i]))
}


pub open spec fn cleanup_pod_claim_match_rule(
    uid: &str, kind: &str, name: &str, claim_uid: &str, claim_name: &str, result: bool,
) -> bool {
    result <==> uid@ == claim_uid@ || (kind@ == "SandboxClaim"@ && name@ == claim_name@)
}

pub open spec fn cleanup_prefix_rule(text: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result <==> prefix.len() <= text.len()
        && forall |i: int| 0 <= i < prefix.len() ==> #[trigger] text[i] == prefix[i]
}

pub open spec fn cleanup_read_pod_parent_rule(kind: &str, api: Seq<u8>, result: bool) -> bool {
    result <==> kind@ == "Sandbox"@ && cleanup_prefix_rule(api, b"agents.x-k8s.io/"@, true)
}

pub open spec fn cleanup_pod_pending_rule(
    name_hit: bool, tracking_hit: bool, label: Option<&str>, claim_uid: &str,
    owner_hit: bool, result: bool,
) -> bool {
    result <==> name_hit || tracking_hit || owner_hit
        || match label { Some(uid) => uid@ == claim_uid@, None => false }
}

pub open spec fn cleanup_pod_owner_rule(
    uid: &str, kind: &str, name: &str, claim_uid: &str, claim_name: &str,
    member_hit: bool, result: bool,
) -> bool {
    result <==> member_hit || cleanup_pod_claim_match_rule(uid, kind, name, claim_uid, claim_name, true)
}

pub open spec fn cleanup_pod_owners_prefix(
    owners: Seq<(&str, &str, &str, bool)>, claim_uid: &str, claim_name: &str, end: int,
) -> bool {
    exists|i: int| 0 <= i < end && {
        let owner = #[trigger] owners[i];
        owner.3 || owner.0@ == claim_uid@
            || (owner.1@ == "SandboxClaim"@ && owner.2@ == claim_name@)
    }
}

pub open spec fn cleanup_pod_owners_rule(
    owners: Seq<(&str, &str, &str, bool)>, claim_uid: &str, claim_name: &str, result: bool,
) -> bool {
    result <==> cleanup_pod_owners_prefix(owners, claim_uid, claim_name, owners.len() as int)
}

pub open spec fn cleanup_parent_read_admitted_rule(
    named: bool, valid_name: bool, valid_uid: bool, result: bool,
) -> bool {
    result <==> !named && valid_name && valid_uid
}

pub open spec fn cleanup_parent_controller_rule(
    count: usize, qualified: bool, valid_name: bool, valid_uid: bool, foreign: bool, result: bool,
) -> bool {
    result <==> count == 1 && qualified && valid_name && valid_uid && foreign
}

pub open spec fn cleanup_cold_orphan_rule(name: Seq<u8>, valid_uid: bool, result: bool) -> bool {
    let prefix = b"cma-claim-"@;
    result <==> valid_uid && cleanup_prefix_rule(name, prefix, true)
        && cleanup_hex_rule(name.subrange(prefix.len() as int, name.len() as int), 48, true)
}

pub open spec fn cleanup_warm_orphan_rule(
    config: &str, expected: &str, tracking_label: Option<&str>, owner_hash: &str,
    same_pool: bool, bound: bool, terminating: bool, suffix_valid: bool, result: bool,
) -> bool {
    result <==> suffix_valid && (!same_pool || (bound && config@ == expected@ && terminating
            && match tracking_label { Some(hash) => hash@ == owner_hash@, None => false }))
}

pub open spec fn cleanup_requires_pod_parent_rule(
    has_parent: bool, attributed_pool: bool, result: bool,
) -> bool {
    result <==> !has_parent && attributed_pool
}

}
