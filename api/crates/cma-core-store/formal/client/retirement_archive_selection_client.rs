use cma_core_store::retirement_archive::catalog_rules::*;
use cma_core_store::retirement_archive::selection_rules::*;
use vstd::prelude::*;

verus! {

fn check_archive_policy_checks() {
    let budget = archive_policy_checks(Policy::Budget);
    let documents = archive_policy_checks(Policy::Documents);
    let empty = archive_policy_checks(Policy::Empty);
    let independent = archive_policy_checks(Policy::Independent);
    let command = archive_policy_checks(Policy::Command);
    assert(budget.budget_shapes && budget.known_version && documents.document_shapes && !documents.known_version && empty.empty && independent.independent && command.known_version); // checks archive_policy_checks_rule with check_archive_policy_checks in retirement_archive_catalog::every_policy_names_its_checks
}

fn check_archive_catalog_complete() {
    let complete = archive_catalog_complete(5, 4, 1, true, true);
    let twice = archive_catalog_complete(4, 4, 1, true, true);
    let undeclared = archive_catalog_complete(5, 4, 1, false, true);
    let deployment = archive_catalog_complete(5, 4, 1, true, false);
    assert(complete && !twice && !undeclared && !deployment); // checks archive_catalog_complete_rule with check_archive_catalog_complete in retirement_archive_catalog::a_catalogue_names_every_declared_collection_once
}

fn check_archive_manifest_collection() {
    let covered = archive_manifest_covers(false, false, false);
    let creation = archive_manifest_covers(true, false, false);
    let outside = archive_manifest_covers(false, true, false);
    let deployment = archive_manifest_covers(false, false, true);
    assert(covered && !creation && !outside && !deployment); // checks archive_manifest_collection_rule with check_archive_manifest_collection in retirement_archive_catalog::a_manifest_leaves_out_evidence_and_foreign_collections
}

fn check_archive_first_name(names: &[&str], name: &str)
    requires names@.len() == 2, names@[0]@ != name@, names@[1]@ == name@,
{
    let found = archive_first_name(names, name);
    assert(found == Some(1usize)); // checks archive_first_name_rule with check_archive_first_name in retirement_archive_catalog::a_name_is_found_at_its_first_place
}

fn check_archive_census_compare() {
    let stale = archive_census_compare(false, true);
    let whole = archive_census_compare(true, true);
    let reduce = archive_census_compare(true, false);
    assert(stale == CensusCompare::Refuse && whole == CensusCompare::Whole && reduce == CensusCompare::Reduce); // checks archive_census_compare_rule with check_archive_census_compare in retirement_archive_catalog::an_older_archive_is_compared_only_with_empty_newer_collections
}

fn check_archive_sandbox_collection(other: &str)
    requires other@ != "sandboxes"@,
{
    let sandbox = archive_sandbox_collection("sandboxes");
    let plain = archive_sandbox_collection(other);
    assert(sandbox && !plain); // checks archive_sandbox_collection_rule with check_archive_sandbox_collection in retirement_archive_catalog::only_the_sandbox_collection_is_special
}

fn check_archive_resource_collection() {
    let workspace = archive_resource_collection(ResourceKind::Workspace);
    let worktree = archive_resource_collection(ResourceKind::Worktree);
    let agent = archive_resource_collection(ResourceKind::Agent);
    assert(workspace@ == "workspaces"@ && worktree@ == "worktrees"@ && agent@ == "agents"@); // checks archive_resource_collection_rule with check_archive_resource_collection in retirement_archive_selection::every_kind_of_resource_has_its_collection
}

fn check_archive_absence() {
    let absent = archive_rows_absent(false);
    let found = archive_rows_absent(true);
    assert(absent && !found); // checks archive_absence_rule with check_archive_absence in retirement_archive_selection::one_found_row_refuses_the_archive
}

fn check_archive_resource() {
    let joined = archive_resource_accepted(true, Some(true), None, true, 3);
    let foreign = archive_resource_accepted(false, None, None, true, 3);
    let workspace = archive_resource_accepted(true, Some(false), None, true, 3);
    let worktree = archive_resource_accepted(true, Some(true), Some(false), true, 3);
    let twice = archive_resource_accepted(true, None, None, false, 3);
    let over = archive_resource_accepted(true, None, None, true, 100_001);
    assert(joined && !foreign && !workspace && !worktree && !twice && !over); // checks archive_resource_rule with check_archive_resource in retirement_archive_selection::a_resource_joins_once_below_its_joined_parents
}

}
