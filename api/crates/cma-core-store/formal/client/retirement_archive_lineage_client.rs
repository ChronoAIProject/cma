use cma_core_store::retirement_archive::lineage_rules::*;
use vstd::prelude::*;

verus! {

fn check_archive_lineage_size() {
    let empty = archive_lineage_fits(0);
    let full = archive_lineage_fits(100_000);
    let over = archive_lineage_fits(100_001);
    assert(empty && full && !over); // checks archive_lineage_size_rule with check_archive_lineage_size in retirement_archive_lineage::the_lineage_has_a_fixed_limit
}

fn check_archive_lineage_sandbox(stored: &str, sandbox: &str)
    requires stored@ != sandbox@,
{
    let same = archive_lineage_same_sandbox(sandbox, sandbox);
    let other = archive_lineage_same_sandbox(stored, sandbox);
    assert(same && !other); // checks archive_lineage_sandbox_rule with check_archive_lineage_sandbox in retirement_archive_lineage::only_the_same_sandbox_name_belongs_to_the_lineage
}

fn check_archive_lineage_agent() {
    let named = archive_lineage_agent(LineageAgent::Text, true);
    let optional = archive_lineage_agent(LineageAgent::Null, false);
    let required = archive_lineage_agent(LineageAgent::Missing, true);
    let other = archive_lineage_agent(LineageAgent::Other, false);
    assert(named == LineageStep::Take && optional == LineageStep::Skip); // checks archive_lineage_agent_rule with check_archive_lineage_agent in retirement_archive_lineage::only_a_text_names_an_agent
    assert(required == LineageStep::Refuse && other == LineageStep::Refuse);
}

fn check_archive_lineage_creation() {
    let first = archive_lineage_creation_binds(1, true, true);
    let later = archive_lineage_creation_binds(2, true, true);
    let workspace = archive_lineage_creation_binds(1, false, true);
    let worktree = archive_lineage_creation_binds(1, true, false);
    assert(first && !later && !workspace && !worktree); // checks archive_lineage_creation_rule with check_archive_lineage_creation in retirement_archive_lineage::only_a_first_creation_entry_in_known_resources_binds
}

}
