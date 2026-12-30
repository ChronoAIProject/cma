use cma_runtime::workspace_name::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_workspace_versioned_name() {
    let workspace = "";
    let kind = "";
    let name = workspace_versioned_name(workspace, kind);
    proof! { reveal_strlit(""); }
    assert(name@ == "workspace:"@ + workspace@ + ":"@ + kind@ + ":v1"@); // checks workspace_versioned_name_rule with workspace_name_client::check_workspace_versioned_name in workspace_name::workspace_names_have_the_exact_prefix_separators_and_suffix
    let setup = workspace_versioned_name("ws", "setup");
    proof! {
        reveal_strlit("workspace:");
        reveal_strlit("ws");
        reveal_strlit(":");
        reveal_strlit("setup");
        reveal_strlit(":v1");
        reveal_strlit("workspace:ws:setup:v1");
    }
    assert(setup@ == "workspace:ws:setup:v1"@);
}

pub fn check_workspace_rendered_identity(operation: &[u8], digest: &[u8]) {
    let absent = workspace_rendered_identity_allowed("ws", "setup", operation, &[]);
    assert(!absent); // checks workspace_rendered_identity_rule with workspace_name_client::check_workspace_rendered_identity in workspace_name::workspace_identity_checks_both_original_renderings
    let empty = workspace_rendered_identity_allowed("", "setup", operation, digest);
    proof! {
        reveal_strlit("");
        assert("".spec_bytes().len() == 0);
    }
    assert(!empty);
}

}
