use cma_runtime::indexed_authority::{Disposition, Resource};
use cma_runtime::mutation_subject::MutationSubject;
use cma_runtime::authority_history::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_authority_route(latest: Option<(u64, Disposition, Option<u64>)>, incoming: (u64, Disposition, Option<u64>)) {
    let result = authority_route(latest, incoming);
    let ok = authority_route(None, (7, Disposition::Present, None));
    let no = authority_route(Some((8, Disposition::Absent, None)), (7, Disposition::Present, None));
    assert(ok is Admit && no is Retired && (latest is None ==> result is Admit)); // checks authority_route_rule with authority_history_client::check_authority_route in authority_history::authority_history_boundaries
}

pub fn check_replay_keys(left: (&[u8], &[u8], &[u8]), right: (&[u8], &[u8], &[u8])) {
    let result = replay_keys(left, right);
    assert(b"c"@.len() == 1 && b"dd"@.len() == 2);
    let ok = replay_keys((b"a", b"b", b"c"), (b"a", b"b", b"c"));
    let no = replay_keys((b"a", b"b", b"c"), (b"a", b"b", b"dd"));
    assert(ok && !no && (result <==> (cma_runtime::enforcement::same_bytes(left.0@, right.0@) && cma_runtime::enforcement::same_bytes(left.1@, right.1@) && cma_runtime::enforcement::same_bytes(left.2@, right.2@)))); // checks replay_keys_rule with authority_history_client::check_replay_keys in authority_history::authority_history_boundaries
}

pub fn check_replay_subject(left: MutationSubject, right: MutationSubject, left_wire: Option<(&[u8], bool)>, right_wire: Option<(&[u8], bool)>) {
    let result = replay_subject(left, right, left_wire, right_wire);
    let ok = replay_subject(MutationSubject::InstallAgentSkill, MutationSubject::InstallAgentSkill, Some((b"a", true)), Some((b"a", true)));
    let no = replay_subject(MutationSubject::InstallAgentSkill, MutationSubject::InstallAgentSkill, Some((b"a", true)), Some((b"a", false)));
    assert(ok && !no && (result <==> (((left_wire is None && right_wire is None) && cma_runtime::mutation_subject::same_subject_coordinates(left, right))
        || (left_wire is Some && right_wire is Some && left_wire->Some_0.1 && right_wire->Some_0.1
            && cma_runtime::enforcement::same_bytes(left_wire->Some_0.0@, right_wire->Some_0.0@))))); // checks replay_subject_rule with authority_history_client::check_replay_subject in authority_history::authority_history_boundaries
}

pub fn check_disposition_byte(kind: Disposition) {
    let result = disposition_byte(kind);
    let ok = disposition_byte(Disposition::Present);
    let no = disposition_byte(Disposition::Absent);
    assert(ok == 1u8 && no == 2u8 && (kind is Absent ==> result == 2)); // checks disposition_byte_rule with authority_history_client::check_disposition_byte in authority_history::authority_history_boundaries
}

pub fn check_authority_effect(subject: MutationSubject) {
    let result = authority_effect(subject);
    let ok = authority_effect(MutationSubject::InstallAgentSkill);
    let no = authority_effect(MutationSubject::RemoveAgentHome { agent: "a" });
    assert(ok && !no && (result <==> (!(subject is RemoveWorktree || subject is RemoveAgentHome || subject is CloseAgent)))); // checks authority_effect_rule with authority_history_client::check_authority_effect in authority_history::authority_history_boundaries
}

pub fn check_duplicate_admission(prior: (u64, Disposition), incoming: (u64, Disposition)) {
    let result = duplicate_admission(prior, incoming);
    let ok = duplicate_admission((9, Disposition::Absent), (9, Disposition::Absent));
    let no = duplicate_admission((9, Disposition::Absent), (10, Disposition::Absent));
    assert(ok && !no && (result <==> (prior.0 == incoming.0 && (prior.1 is Present <==> incoming.1 is Present)))); // checks duplicate_admission_rule with authority_history_client::check_duplicate_admission in authority_history::authority_history_boundaries
}

pub fn check_ordered_install(prior: (Option<u64>, u64), incoming: (Option<u64>, u64)) {
    let result = ordered_install(prior, incoming);
    let ok = ordered_install((Some(1), 7), (Some(2), 8));
    let no = ordered_install((Some(1), 8), (Some(2), 8));
    assert(ok && !no && (result <==> (prior.0 is Some && incoming.0 is Some && prior.0->Some_0 < incoming.0->Some_0 && prior.1 < incoming.1))); // checks ordered_install_rule with authority_history_client::check_ordered_install in authority_history::authority_history_boundaries
}

pub fn check_history_fence(retired: Option<u64>, present: u64) {
    let result = history_fence(retired, present);
    let ok = history_fence(Some(9), 9);
    let no = history_fence(Some(8), 9);
    assert(ok && !no && (result <==> (retired is Some ==> present <= retired->Some_0))); // checks history_fence_rule with authority_history_client::check_history_fence in authority_history::authority_history_boundaries
}

pub fn check_retained_stamp(stored: (u32, &str, Option<u64>), sandbox: &str, generation: Option<u64>, fence: u64) {
    let result = retained_stamp(stored, sandbox, generation, fence);
    proof { reveal_strlit("s"); }
    let ok = retained_stamp((1, "s", None), "s", None, 1);
    let no = retained_stamp((1, "s", None), "s", None, 0);
    assert(ok && !no && (result <==> (stored.0 == 1 && stored.1@ == sandbox@ && stored.2 == generation && fence > 0))); // checks retained_stamp_rule with authority_history_client::check_retained_stamp in authority_history::authority_history_boundaries
}

pub fn check_indexed_resource(saved: Resource, computed: Resource, stored: Disposition, expected: Disposition) {
    let result = indexed_resource(saved, computed, stored, expected);
    proof { reveal_strlit("x"); }
    let ok = indexed_resource(Resource::Process("x", None), Resource::Process("x", None), Disposition::Present, Disposition::Present);
    let no = indexed_resource(Resource::Process("x", None), Resource::Process("x", Some(1)), Disposition::Present, Disposition::Present);
    assert(ok && !no && (result <==> (cma_runtime::indexed_authority::resource_matches_rule(saved, computed, true) && (stored is Present <==> expected is Present)))); // checks indexed_resource_rule with authority_history_client::check_indexed_resource in authority_history::authority_history_boundaries
}

pub fn check_skill_path(subject: MutationSubject) {
    let result = skill_path(subject);
    let ok = skill_path(MutationSubject::InstallAgentSkill);
    let no = skill_path(MutationSubject::CloseAgent { agent: "a" });
    assert(ok && !no && (result <==> (subject is InstallAgentSkill))); // checks skill_path_rule with authority_history_client::check_skill_path in authority_history::authority_history_boundaries
}
}
