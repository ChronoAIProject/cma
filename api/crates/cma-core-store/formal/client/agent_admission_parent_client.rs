use cma_core_store::agent_admission::parent::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn only_a_paused_sandbox_is_revived_for_its_child() {
    let paused = parent_step(SandboxStatus::Paused);
    let active = parent_step(SandboxStatus::Active);
    let reviving = parent_step(SandboxStatus::Reviving);
    assert(paused is Revive && active is Raise && reviving is Raise); // checks child_parent_step_rule with agent_admission_parent_client::only_a_paused_sandbox_is_revived_for_its_child in agent_admission_parent::only_a_paused_sandbox_is_revived_for_its_child
}

pub fn a_revival_starts_at_the_stored_owner_epoch() {
    let absent = child_revival_epoch(StoredEpoch::Absent);
    let owned = child_revival_epoch(StoredEpoch::Number(4));
    let unowned = child_revival_epoch(StoredEpoch::Number(0));
    let damaged = child_revival_epoch(StoredEpoch::Other);
    assert(absent == Some(0u64) && owned == Some(4u64) && unowned is None && damaged is None); // checks child_revival_epoch_rule with agent_admission_parent_client::a_revival_starts_at_the_stored_owner_epoch in agent_admission_parent::a_revival_starts_at_the_stored_owner_epoch
}

}
