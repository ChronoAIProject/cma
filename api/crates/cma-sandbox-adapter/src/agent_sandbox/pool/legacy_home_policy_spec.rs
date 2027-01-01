verus! {

pub open spec fn legacy_home_member_rule(
    member: &LegacyHomeMember<'_>, expected: (&str, &str), authority: (&str, &str, &str),
    result: bool,
) -> bool {
    let owners = member.owners@;
    result <==> member.name@ == expected.0@
        && match (member.namespace, member.uid, member.version) {
            (Some(namespace), Some(uid), Some(version)) =>
                namespace@ == expected.1@ && uid@.len() > 0 && version@.len() > 0,
            _ => false,
        }
        && !member.deleting
        && owners.len() == 1
        && owners[0].0@ == authority.0@ && owners[0].1@ == "SandboxClaim"@
        && owners[0].2@ == authority.1@ && owners[0].3@ == authority.2@
        && owners[0].4 == Some(true)
}

pub open spec fn legacy_home_pvc_lineage_rule(
    observed: (Option<&str>, Option<&str>), expected: (&str, &str), result: bool,
) -> bool {
    result <==> match observed {
        (Some(seed), Some(pool)) => seed@ == expected.0@ && pool@ == expected.1@,
        _ => false,
    }
}

pub open spec fn legacy_home_owned_pvc_rule(
    owner_valid: bool, allocation_recorded: bool, marked_managed: bool, result: bool,
) -> bool {
    result <==> !(allocation_recorded || marked_managed || !owner_valid)
}

pub open spec fn legacy_home_template_edits_rule(
    init: (bool, bool), probe: (bool, bool), result: (bool, bool),
) -> bool {
    (result.0 <==> init.0 && init.1) && (result.1 <==> !probe.0 && probe.1)
}

}
