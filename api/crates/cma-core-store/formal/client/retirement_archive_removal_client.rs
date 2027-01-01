use cma_core_store::retirement_archive::removal_rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
use vstd::prelude::*;

verus! {

fn check_retirement_done(operation: &str, other: &str)
    requires operation@ != other@,
{
    let done = retirement_done(Some((MajorOpKind::RetireSandbox, operation)), operation, SandboxStatus::Retired);
    assert(done);
    let foreign = retirement_done(Some((MajorOpKind::RetireSandbox, other)), operation, SandboxStatus::Retired);
    let paused = retirement_done(Some((MajorOpKind::PauseSandbox, operation)), operation, SandboxStatus::Retired);
    let retiring = retirement_done(Some((MajorOpKind::RetireSandbox, operation)), operation, SandboxStatus::Retiring);
    let free = retirement_done(None, operation, SandboxStatus::Retired);
    assert(!foreign && !paused && !retiring && !free); // checks retirement_done_rule with check_retirement_done in retirement_archive_removal::only_the_operation_that_retired_a_sandbox_removes_it
}

fn check_retention_over() {
    let erased = retention_over(None, 7);
    let reached = retention_over(Some(7), 7);
    assert(erased && reached);
    let early = retention_over(Some(6), 7);
    assert(!early); // checks retention_over_rule with check_retention_over in retirement_archive_removal::data_is_kept_until_its_deadline
}

fn check_retirement_confirmed(one: &str, other: &str)
    requires one@ != other@,
{
    let sent = RetirementEnd { sandbox: one, owner: one, operation: one, fence: 4 };
    let stands = retirement_confirmed(SandboxStatus::Retired, sent, sent, (Some(one), one));
    assert(stands);
    let owner = retirement_confirmed(SandboxStatus::Retired, RetirementEnd { sandbox: one, owner: other, operation: one, fence: 4 }, sent, (Some(one), one));
    let fence = retirement_confirmed(SandboxStatus::Retired, RetirementEnd { sandbox: one, owner: one, operation: one, fence: 5 }, sent, (Some(one), one));
    let deadline = retirement_confirmed(SandboxStatus::Retired, sent, sent, (Some(other), one));
    let missing = retirement_confirmed(SandboxStatus::Retired, sent, sent, (None, one));
    let retiring = retirement_confirmed(SandboxStatus::Retiring, sent, sent, (Some(one), one));
    assert(!owner && !fence && !deadline && !missing && !retiring); // checks retirement_confirmed_rule with check_retirement_confirmed in retirement_archive_removal::a_retirement_is_confirmed_only_by_its_own_row
}

}
