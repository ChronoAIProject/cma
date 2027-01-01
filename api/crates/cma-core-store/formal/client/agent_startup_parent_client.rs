use cma_core_store::agent_log_segments::startup_failure::parent::rules::*;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::{AgentStatus, SandboxStatus, WorktreeStatus},
    OpExecPhase,
};
use vstd::prelude::*;

verus! {

pub fn a_create_ends_only_its_own_unopened_agent<'a>(place: Place<'a>, elsewhere: Place<'a>, create: &'a str, other: &'a str)
    requires place.sandbox@ != elsewhere.sandbox@, place.owner@ == elsewhere.owner@, create@ != other@,
{
    let own = Created { place, operation: Some(create) };
    let row = AgentRow {
        status: AgentStatus::Starting, never_opened: true, receiver: false, runtime: false, stop_requested: false,
        work_leased: false, operating: true, message_open: true,
    };
    let starting = bootstrap_step(own, own, row);
    let idle = bootstrap_step(own, own, AgentRow { operating: false, ..row });
    let foreign = bootstrap_step(own, Created { place, operation: Some(other) }, row);
    let unnamed = bootstrap_step(Created { place, operation: None }, Created { place, operation: None }, row);
    let moved = bootstrap_step(own, Created { place: elsewhere, operation: Some(create) }, row);
    let opened = bootstrap_step(own, own, AgentRow { never_opened: false, ..row });
    let received = bootstrap_step(own, own, AgentRow { receiver: true, ..row });
    let attached = bootstrap_step(own, own, AgentRow { runtime: true, ..row });
    let ready = bootstrap_step(own, own, AgentRow { status: AgentStatus::Ready, ..row });
    let waiting = bootstrap_step(own, own, AgentRow { status: AgentStatus::Failed, operating: false, ..row });
    let ended = bootstrap_step(own, own, AgentRow { status: AgentStatus::Failed, operating: false, message_open: false, ..row });
    assert(starting is Fail && idle is Refuse && foreign is Refuse && unnamed is Refuse && moved is Refuse && opened is Refuse && received is Refuse && attached is Refuse && ready is Refuse && waiting is Refuse && ended is Settled); // checks bootstrap_step_rule with agent_startup_parent_client::a_create_ends_only_its_own_unopened_agent in agent_startup_parent::a_create_ends_only_its_own_unopened_agent
}

pub fn a_failed_create_ends_its_unclaimed_agent<'a>(place: Place<'a>, create: &'a str, id: &'a str, tree: &'a str, member: &'a str)
    requires member@ != "unclaimed"@,
{
    let created = Created { place, operation: Some(create) };
    let parent = FailedParent { created, status: SandboxStatus::Failed };
    let agent = WaitingAgent {
        id, worktree: tree, created, status: AgentStatus::Starting,
        stop_requested: false, work_leased: false, runtime_unused: true,
    };
    let row = EmptyTree { id: tree, agent: Some(id), place, status: WorktreeStatus::Creating, empty: true };
    let lease = LeaseObservation {
        id: create, kind: MajorOpKind::StartAgent, fence: 1, owner: "unclaimed",
        until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 1,
    };
    let claimed = LeaseObservation { owner: member, ..lease };
    let own = ends_with_parent(parent, agent, Some(&lease), row);
    let taken = ends_with_parent(parent, agent, Some(&claimed), row);
    let released = ends_with_parent(parent, agent, None, row);
    let active = ends_with_parent(FailedParent { status: SandboxStatus::Active, ..parent }, agent, Some(&lease), row);
    let written = ends_with_parent(parent, agent, Some(&lease), EmptyTree { empty: false, ..row });
    assert(own && !taken && !released && !active && !written); // checks bootstrap_end_rule with agent_startup_parent_client::a_failed_create_ends_its_unclaimed_agent in agent_startup_parent::a_failed_create_ends_its_unclaimed_agent
}

pub fn an_open_message_needs_its_waiting_command() {
    let none = command_fits(false, false, false);
    let own = command_fits(true, true, true);
    let lost = command_fits(false, false, true);
    let settled = command_fits(true, false, true);
    let foreign = command_fits(true, true, false);
    assert(none && own && !lost && !settled && !foreign); // checks bootstrap_command_rule with agent_startup_parent_client::an_open_message_needs_its_waiting_command in agent_startup_parent::an_open_message_needs_its_waiting_command
}

pub fn one_place_has_one_owner_sandbox_and_workspace<'a>(place: Place<'a>, other: &'a str)
    requires other@ != place.owner@, other@ != place.sandbox@, other@ != place.workspace@,
{
    let own = same_place(place, place);
    let owner = same_place(place, Place { owner: other, ..place });
    let sandbox = same_place(place, Place { sandbox: other, ..place });
    let workspace = same_place(place, Place { workspace: other, ..place });
    assert(own && !owner && !sandbox && !workspace); // checks same_place_rule with agent_startup_parent_client::one_place_has_one_owner_sandbox_and_workspace in agent_startup_parent::a_create_ends_only_its_own_unopened_agent
}

pub fn one_create_names_the_place_and_the_operation<'a>(place: Place<'a>, elsewhere: Place<'a>, create: &'a str, other: &'a str)
    requires place.sandbox@ != elsewhere.sandbox@, place.owner@ == elsewhere.owner@, create@ != other@,
{
    let own = Created { place, operation: Some(create) };
    let both = same_create(own, own);
    let foreign = same_create(own, Created { place, operation: Some(other) });
    let moved = same_create(own, Created { place: elsewhere, operation: Some(create) });
    let unnamed = same_create(Created { place, operation: None }, Created { place, operation: None });
    assert(both && !foreign && !moved && !unnamed); // checks created_together with agent_startup_parent_client::one_create_names_the_place_and_the_operation in agent_startup_parent::a_create_ends_only_its_own_unopened_agent
}

pub fn an_unclaimed_start_has_the_first_fence_and_no_member<'a>(create: &'a str, other: &'a str, member: &'a str)
    requires create@ != other@, member@ != "unclaimed"@,
{
    let lease = LeaseObservation {
        id: create, kind: MajorOpKind::StartAgent, fence: 1, owner: "unclaimed",
        until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 1,
    };
    let own = unclaimed_startup(&lease, Some(create));
    let foreign = unclaimed_startup(&lease, Some(other));
    let unnamed = unclaimed_startup(&lease, None);
    let claimed = unclaimed_startup(&LeaseObservation { owner: member, ..lease }, Some(create));
    let later = unclaimed_startup(&LeaseObservation { fence: 2, ..lease }, Some(create));
    assert(own && !foreign && !unnamed && !claimed && !later); // checks unclaimed_start with agent_startup_parent_client::an_unclaimed_start_has_the_first_fence_and_no_member in agent_startup_parent::a_create_ends_only_its_own_unopened_agent
}

}
