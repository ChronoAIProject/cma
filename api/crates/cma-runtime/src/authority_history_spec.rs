use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn authority_route_rule(latest: Option<(u64, Disposition, Option<u64>)>, incoming: (u64, Disposition, Option<u64>), result: AuthorityRoute) -> bool {
    match latest {
        None => result is Admit,
        Some((fence, kind, seq)) => {
            let retired = kind is Absent && incoming.1 is Present;
            let stale = !retired && incoming.0 < fence;
            let advance = incoming.0 > fence && seq is Some && incoming.2 is Some
                && seq->Some_0 < incoming.2->Some_0;
            (result is Retired <==> retired)
                && (result is Stale <==> stale)
                && (result is Admit <==> !retired && !stale && advance)
                && (result is Compare <==> !retired && !stale && !advance)
        }
    }
}

pub open spec fn replay_keys_rule(left: (&[u8], &[u8], &[u8]), right: (&[u8], &[u8], &[u8]), result: bool) -> bool {
    result <==> (crate::enforcement::same_bytes(left.0@, right.0@) && crate::enforcement::same_bytes(left.1@, right.1@) && crate::enforcement::same_bytes(left.2@, right.2@))
}

pub open spec fn replay_subject_rule(left: MutationSubject, right: MutationSubject, left_wire: Option<(&[u8], bool)>, right_wire: Option<(&[u8], bool)>, result: bool) -> bool {
    result <==> (((left_wire is None && right_wire is None) && crate::mutation_subject::same_subject_coordinates(left, right))
        || (left_wire is Some && right_wire is Some && left_wire->Some_0.1 && right_wire->Some_0.1
            && crate::enforcement::same_bytes(left_wire->Some_0.0@, right_wire->Some_0.0@)))
}

pub open spec fn disposition_byte_rule(kind: Disposition, result: u8) -> bool {
    (kind is Present ==> result == 1) && (kind is Absent ==> result == 2)
}

pub open spec fn authority_effect_rule(subject: MutationSubject, result: bool) -> bool {
    result <==> (!(subject is RemoveWorktree || subject is RemoveAgentHome || subject is CloseAgent))
}

pub open spec fn duplicate_admission_rule(prior: (u64, Disposition), incoming: (u64, Disposition), result: bool) -> bool {
    result <==> (prior.0 == incoming.0 && (prior.1 is Present <==> incoming.1 is Present))
}

pub open spec fn ordered_install_rule(prior: (Option<u64>, u64), incoming: (Option<u64>, u64), result: bool) -> bool {
    result <==> (prior.0 is Some && incoming.0 is Some && prior.0->Some_0 < incoming.0->Some_0 && prior.1 < incoming.1)
}

pub open spec fn history_fence_rule(retired: Option<u64>, present: u64, result: bool) -> bool {
    result <==> (retired is Some ==> present <= retired->Some_0)
}

pub open spec fn retained_stamp_rule(stored: (u32, &str, Option<u64>), sandbox: &str, generation: Option<u64>, fence: u64, result: bool) -> bool {
    result <==> (stored.0 == 1 && stored.1@ == sandbox@ && stored.2 == generation && fence > 0)
}

pub open spec fn indexed_resource_rule(saved: Resource, computed: Resource, stored: Disposition, expected: Disposition, result: bool) -> bool {
    result <==> (crate::indexed_authority::resource_matches_rule(saved, computed, true) && (stored is Present <==> expected is Present))
}

pub open spec fn skill_path_rule(subject: MutationSubject, result: bool) -> bool {
    result <==> (subject is InstallAgentSkill)
}
}
