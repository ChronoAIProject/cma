use vstd::utf8::encode_utf8;

verus! {

pub open spec fn rollout_policy_json_bound(raw: Seq<u8>, valid: bool) -> bool {
    valid == (raw.len() <= 49_152)
}

pub open spec fn rollout_token_char(scalar: char) -> bool {
    let code = scalar as u32;
    32 <= code && (code < 127 || 160 <= code) && !scalar.is_whitespace()
}

pub open spec fn rollout_token_rule(text: Seq<char>, valid: bool) -> bool {
    valid == (forall |i: int| 0 <= i < text.len() ==> rollout_token_char(#[trigger] text[i]))
}

pub open spec fn token_prefix(text: Seq<char>, rest: Seq<char>) -> bool {
    let read = text.len() - rest.len();
    &&& 0 <= read <= text.len()
    &&& rest =~= text.skip(read)
    &&& forall |i: int| 0 <= i < read ==> rollout_token_char(#[trigger] text[i])
}

pub open spec fn valid_cohort_id(id: Seq<char>) -> bool {
    &&& 0 < encode_utf8(id).len() <= 512
    &&& id != "*"@
    &&& rollout_token_rule(id, true)
}

pub open spec fn distinct_cohort_ids(ids: Seq<String>) -> bool {
    forall |i: int, j: int| 0 <= j < i < ids.len() ==> (#[trigger] ids[i])@ != (#[trigger] ids[j])@
}

pub open spec fn rollout_ids_rule(ids: Seq<String>, valid: bool) -> bool {
    valid == (distinct_cohort_ids(ids)
        && (forall |i: int| 0 <= i < ids.len() ==> valid_cohort_id((#[trigger] ids[i])@)))
}

pub open spec fn rollout_policy_rule(
    enabled: bool, agents: Seq<String>, owners: Seq<String>, seed: Seq<char>,
    basis_points: u16, valid: bool,
) -> bool {
    valid == {
        &&& agents.len() + owners.len() <= 64
        &&& basis_points <= 10_000
        &&& encode_utf8(seed).len() <= 128
        &&& rollout_token_rule(seed, true)
        &&& (basis_points > 0 ==> seed.len() > 0)
        &&& (enabled ==> agents.len() + owners.len() > 0 || basis_points > 0)
        &&& rollout_ids_rule(agents, true)
        &&& rollout_ids_rule(owners, true)
    }
}

pub open spec fn rollout_policy_scope_rule(
    name: GateName, owners: Seq<String>, seed: Seq<char>, basis_points: u16, valid: bool,
) -> bool {
    valid == (name is Segments || (owners.len() == 0 && seed.len() == 0 && basis_points == 0))
}

pub open spec fn rollout_gate_integer_fields(fields: Seq<&str>) -> bool {
    fields.len() == 3 && (fields[0]@, fields[1]@, fields[2]@)
        == ("format_version"@, "revision"@, "admission_fence"@)
}

pub open spec fn rollout_gate_record_rule(
    expected: GateName, actual: GateName, format: i64, revision: i64, admission: i64, valid: bool,
) -> bool {
    valid == (actual == expected && format == 1 && revision > 0 && admission >= 0)
}

pub open spec fn rollout_gate_lookup_rule(name: GateName, plan: GateLookup) -> bool {
    plan.collection@ == "agent_log_gates"@ && plan.id_field@ == "_id"@
        && plan.name == name && !plan.snapshot
}

pub open spec fn cohort_membership_rule(ids: Seq<String>, subject: Seq<char>, found: bool) -> bool {
    found == (exists |i: int| 0 <= i < ids.len() && (#[trigger] ids[i])@ == subject)
}

pub open spec fn cohort_selection_rule(
    enabled: bool, agents: Seq<String>, owners: Seq<String>, seed: &str, agent: &str,
    owner: &str, incarnation: &str, basis_points: u16, result: CohortSelection,
) -> bool {
    let named = cohort_membership_rule(agents, agent@, true)
        || cohort_membership_rule(owners, owner@, true);
    match result {
        CohortSelection::Excluded => !enabled || (!named && basis_points == 0),
        CohortSelection::Named => enabled && named,
        CohortSelection::Bucket { seed: input_seed, agent: input_agent, incarnation: input_incarnation, basis_points: threshold } =>
            enabled && !named && basis_points > 0
            && (input_seed@, input_agent@, input_incarnation@, threshold)
                == (seed@, agent@, incarnation@, basis_points),
    }
}

pub open spec fn cohort_threshold_rule(bucket: u16, basis_points: u16, selected: bool) -> bool {
    selected == (bucket < basis_points)
}

pub open spec fn cohort_hash_fields_rule(seed: &str, agent: &str, incarnation: &str, fields: (&str, [&str; 3])) -> bool {
    fields.0@ == "cma.agent-log.cohort.v1\0"@
        && (fields.1@[0]@, fields.1@[1]@, fields.1@[2]@) == (seed@, agent@, incarnation@)
}

pub open spec fn big_endian_prefix(bytes: Seq<u8>, count: nat) -> nat
    decreases count,
{
    if count == 0 { 0 } else { 256 * big_endian_prefix(bytes, (count - 1) as nat) + bytes[count - 1] as nat }
}

pub open spec fn cohort_digest_bucket_rule(bytes: Seq<u8>, bucket: u16) -> bool {
    bucket as nat == big_endian_prefix(bytes, 8) % 10_000
}

pub open spec fn pending_gate_order_rule(gates: Seq<GateName>) -> bool {
    gates.len() == 2 && (gates[0], gates[1]) == (GateName::CapacityRecovery, GateName::Segments)
}

pub open spec fn pending_gate_continuation_rule(selected: Option<bool>, proceed: bool) -> bool {
    proceed == (selected == Some(true))
}

pub open spec fn gate_fence_rule(
    name: GateName, selected: bool, revision: i64, admission_fence: i64, plan: FencePlan,
) -> bool {
    match plan {
        FencePlan::Closed => !selected,
        FencePlan::Exhausted => selected && admission_fence == i64::MAX,
        FencePlan::Write { proof, admission_fence: used_fence } =>
            selected && admission_fence < i64::MAX && (proof.name, proof.revision, used_fence)
                == (name, revision, admission_fence),
    }
}

pub open spec fn gate_replacement_rule<S>(
    expected: i64, requested: &str, current: Option<CurrentGate<S>>, result: Option<GateReplacement<S>>,
) -> bool {
    let allowed = match current {
        Some(row) => row.revision == expected && (row.seed@ == ""@ || row.seed@ == requested@),
        None => expected == 0,
    };
    (result is Some) == allowed && (result matches Some(next) ==> match current {
        Some(row) => next.incumbent == Some((row.revision, row.admission_fence))
            && next.admission_fence == row.admission_fence && next.slots@ == row.slots@,
        None => next.incumbent is None && next.admission_fence == 0 && next.slots@.len() == 0,
    })
}

}
