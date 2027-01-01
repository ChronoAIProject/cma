use cma_core_store::agent_worker_transaction::skill_result::rules::*;
use vstd::prelude::*;

verus! {

fn exactly_a_pending_skill_carries_a_guard() {
    let given = needed_guard(true, Some(7u64));
    let none = needed_guard::<u64>(false, None);
    let lost = needed_guard::<u64>(true, None);
    let extra = needed_guard(false, Some(7u64));
    assert(given == Ok::<Option<u64>, SkillResultRefusal>(Some(7u64)) && none == Ok::<Option<u64>, SkillResultRefusal>(None) && lost is Err && extra is Err); // checks skill_result_guard_rule with skill_result_client::exactly_a_pending_skill_carries_a_guard in skill_result_fence::exactly_a_pending_skill_carries_a_guard
}

fn a_stored_parent_is_kept() {
    let kept = stored_parent(Some(7u64));
    let missing = stored_parent::<u64>(None);
    assert(kept == Ok::<u64, SkillResultRefusal>(7u64) && missing is Err && missing->Err_0 is ParentMissing); // checks skill_parent_stored_rule with skill_result_client::a_stored_parent_is_kept in skill_result_fence::a_missing_or_unreadable_parent_ends_the_publication
}

}
