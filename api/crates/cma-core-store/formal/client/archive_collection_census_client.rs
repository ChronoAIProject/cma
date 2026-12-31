use cma_core_store::retirement_archive::census_rules::collection_census_matches;
use vstd::prelude::*;

verus! {

pub fn census_requires_original_unique_names() {
    let reordered = collection_census_matches(&["sandboxes", "agents"], &["agents", "sandboxes"]);
    let wrong = collection_census_matches(&["sandboxes", "worktrees"], &["agents", "sandboxes"]);
    let duplicate = collection_census_matches(&["agents", "agents"], &["agents", "agents"]);
    let missing = collection_census_matches(&["agents"], &["agents", "sandboxes"]);
    assert(reordered && !wrong && !duplicate && !missing); // checks archive_collection_census_rule with census_requires_original_unique_names in retirement_archive_census::archive_census_preserves_collection_membership
}

}
