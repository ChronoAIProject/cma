use cma_trigger::inline_profile_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_inline_workspace_location(url: &str, reference: &str) {
    let absent = inline_workspace_location(None);
    assert(absent is Directory);
    let repository = inline_workspace_location(Some((url, None)));
    assert(repository == InlineWorkspaceLocation::Repository(url, None)); // checks inline_workspace_location_result with check_inline_workspace_location in inline_profiles_preserve_linked_private_revisions_and_workspace_location
    let pinned = inline_workspace_location(Some((url, Some(reference))));
    assert(pinned == InlineWorkspaceLocation::Repository(url, Some(reference)));
}
}
