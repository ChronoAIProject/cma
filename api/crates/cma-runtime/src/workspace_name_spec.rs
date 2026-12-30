use crate::admission::workspace_identity_rule;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn workspace_name_text(workspace: &str, kind: &str) -> Seq<char> {
    "workspace:"@ + workspace@ + ":"@ + kind@ + ":v1"@
}

pub open spec fn workspace_versioned_name_rule(workspace: &str, kind: &str, result: Seq<char>) -> bool {
    result =~= workspace_name_text(workspace, kind)
}

pub open spec fn workspace_rendered_identity_rule(
    workspace: &str, kind: &str, operation: Seq<u8>, digest: Seq<u8>, allowed: bool,
) -> bool {
    let primary = encode_utf8(workspace_name_text(workspace, kind));
    let credentials = encode_utf8(workspace_name_text(workspace, "credential-setup"));
    let eligible = workspace_identity_rule(workspace.spec_bytes(), kind.spec_bytes(), operation,
        primary, credentials, digest, true);
    &&& (allowed ==> eligible)
    &&& (eligible ==> allowed)
}

}
