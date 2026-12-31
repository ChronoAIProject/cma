use vstd::string::StringSliceAdditionalSpecFns;
use cma_runtime_wire::provider_finality::{
    provider_finality_digest_rule, provider_finality_identifier_rule,
};

verus! {

pub open spec fn codex_prepared_component_rule(value: &str, allowed: bool) -> bool {
    allowed == (provider_finality_identifier_rule(value@)
        && value@ != "."@ && value@ != ".."@
        && forall |i: int| 0 <= i < value.spec_bytes().len()
            ==> #[trigger] value.spec_bytes()[i] != b'/')
}

pub open spec fn codex_prepared_request_rule(
    fence: u64, operation: &str, agent: &str, workspace: &str, worktree: &str, allowed: bool,
) -> bool {
    allowed == (fence > 0
        && provider_finality_digest_rule(operation.spec_bytes())
        && codex_prepared_component_rule(agent, true)
        && codex_prepared_component_rule(workspace, true)
        && codex_prepared_component_rule(worktree, true))
}

pub open spec fn codex_prepared_readback_rule(
    expected: PreparedAdoptionIdentity<'_>,
    observed: PreparedAdoptionIdentity<'_>,
    stream: u128,
    allowed: bool,
) -> bool {
    let exact_operation = expected.fence == observed.fence
        && expected.operation@ == observed.operation@
        && expected.conversation@ == observed.conversation@;
    let exact_resources = expected.agent@ == observed.agent@
        && expected.home@ == observed.home@
        && expected.worktree@ == observed.worktree@;
    allowed == (exact_operation && exact_resources && stream > 0)
}

pub open spec fn codex_lower_hex_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn codex_prepared_branch_rule(name: Seq<u8>, branch: Seq<u8>, allowed: bool) -> bool {
    allowed == (
        branch.len() == name.len() + 69
        && branch[0] == b'c' && branch[1] == b'm' && branch[2] == b'a' && branch[3] == b'/'
        && branch[name.len() as int + 4] == b'-'
        && (forall |i: int| 0 <= i < name.len() ==> #[trigger] branch[4 + i] == name[i])
        && (forall |i: int| name.len() + 5 <= i < branch.len()
            ==> codex_lower_hex_byte(#[trigger] branch[i]))
    )
}

pub open spec fn codex_prepared_commit_rule(value: Seq<u8>, allowed: bool) -> bool {
    allowed == ((value.len() == 40 || value.len() == 64)
        && forall |i: int| 0 <= i < value.len() ==> codex_lower_hex_byte(#[trigger] value[i]))
}


pub open spec fn codex_prepared_receipt_rule(
    expected: PreparedAdoptionIdentity<'_>,
    observed: PreparedAdoptionIdentity<'_>,
    stream: u128,
    name: &str,
    branch: &str,
    commit: &str,
    allowed: bool,
) -> bool {
    allowed == (codex_prepared_readback_rule(expected, observed, stream, true)
        && codex_prepared_branch_rule(name.spec_bytes(), branch.spec_bytes(), true)
        && codex_prepared_commit_rule(commit.spec_bytes(), true))
}

}
