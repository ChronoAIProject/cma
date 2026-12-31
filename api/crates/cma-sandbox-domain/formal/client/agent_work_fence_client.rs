use cma_sandbox_domain::agent_work::{
    hydrated_operation_fence, same_resolved_agent_skill, settle_agent_work_fields, work_control_fence, ResolvedAgentSkill,
};
use cma_sandbox_domain::profiles::SkillSource;
use cma_types::SkillId;
use vstd::prelude::*;

verus! {

pub fn check_hydrated_fence(recorded: u64, observed: u64) {
    let retained = hydrated_operation_fence(u64::MAX, 1);
    let advanced = hydrated_operation_fence(1, 2);
    let equal = hydrated_operation_fence(7, 7);
    assert(retained == u64::MAX && advanced == 2 && equal == 7); // checks hydrated_fence_rule with agent_work_fence_client::check_hydrated_fence in agent_work_fences::stored_operation_fence_is_monotone
    let result = hydrated_operation_fence(recorded, observed);
    assert(result >= recorded && result >= observed);
    assert(result == recorded || result == observed);
}

pub fn check_work_control_fence(operation: u64, next_work: u64, successor: u64) {
    let advanced = work_control_fence(3, 1, 2);
    let zero = work_control_fence(3, 0, 2);
    let limit = work_control_fence(i64::MAX as u64 - 1, 1, 2);
    assert(advanced == Some(4u64) && zero is None && limit is None); // checks work_control_fence_rule with agent_work_fence_client::check_work_control_fence in agent_work_fences::control_fence_preserves_all_three_lower_bounds
    let result = work_control_fence(operation, next_work, successor);
    assert(result is Some ==> result->0 > operation && result->0 >= next_work && result->0 >= successor);
    assert(result is Some ==> next_work > 0 && result->0 < i64::MAX as u64);
}

pub fn check_resolved_agent_skill_equality(left: &ResolvedAgentSkill, right: &ResolvedAgentSkill) {
    let equal = same_resolved_agent_skill(left, right);
    assert(equal ==> left.archive_sha256@ == right.archive_sha256@); // checks resolved_agent_skill_equality_rule with agent_work_fence_client::check_resolved_agent_skill_equality in agent_work_fences::retained_skill_preserves_name_and_archive
    assert(equal ==> left.source == right.source && left.id.0@ == right.id.0@ && left.version@ == right.version@);
    assert(equal ==> (left.name is Some) == (right.name is Some));
    assert(equal && left.name is Some ==> left.name->0@ == right.name->0@);
    let absent_name = ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: SkillId("skill".to_owned()),
        name: None,
        version: "1".to_owned(),
        archive_sha256: "archive".to_owned(),
    };
    let empty_name = ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: SkillId("skill".to_owned()),
        name: Some("".to_owned()),
        version: "1".to_owned(),
        archive_sha256: "archive".to_owned(),
    };
    let replay = same_resolved_agent_skill(&absent_name, &absent_name);
    let changed = same_resolved_agent_skill(&absent_name, &empty_name);
    assert(replay && !changed);
}

pub fn check_agent_work_settled_fields() {
    let mut ready = "old time".to_owned();
    let mut attempts = 3u32;
    let mut skill_lease = Some(4u64);
    let mut delay = Some("cleanup time".to_owned());
    let mut op_lease = Some(7u32);
    settle_agent_work_fields(
        &mut ready, &mut attempts, &mut skill_lease, &mut delay, &mut op_lease, "new time".to_owned(),
    );
    assert(ready@ == "new time"@ && attempts == 0 && skill_lease is None && delay is None && op_lease is None); // checks agent_work_settled_fields with agent_work_fence_client::check_agent_work_settled_fields in agent_work_fences::settlement_keeps_retained_evidence_and_fences
}

}
