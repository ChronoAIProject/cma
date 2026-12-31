use cma_sandbox_adapter::codex_filesystem_policy::protect_provider_credentials;
use vstd::prelude::*;

verus! {

pub fn check_codex_filesystem_paths(owner: bool, paths: &mut Vec<String>) {
    let ghost original = paths@;
    protect_provider_credentials(owner, paths);
    let ghost added = if owner { 0int } else { 2int };
    let ghost preserves = paths@.len() == original.len() + added
        && forall |i: int| 0 <= i < original.len() ==> #[trigger] paths@[i] == original[i];
    let ghost appended = owner || (paths@[original.len() as int]@ == ".codex/auth.json"@
        && paths@.last()@ == "cma/.codex/auth.json"@);
    assert(preserves && appended) by { // checks codex_filesystem_paths_rule with check_codex_filesystem_paths in codex_filesystem_protection
        if !owner {
            assert forall |i: int| 0 <= i < original.len()
                implies #[trigger] paths@[i] == original[i] by {
                    assert(paths@.take(original.len() as int)[i] == original[i]);
                };
        }
    };
}

pub fn check_empty_request_paths() {
    let mut delegated = Vec::new();
    let mut owner = Vec::new();
    protect_provider_credentials(false, &mut delegated);
    protect_provider_credentials(true, &mut owner);
    assert(owner@.len() == 0);
    assert(delegated@.len() == 2);
    assert(delegated@[0]@ == ".codex/auth.json"@);
    assert(delegated@[1]@ == "cma/.codex/auth.json"@);
}

}
