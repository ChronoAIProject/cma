use cma_sandbox_contract::workspace_removal::validation::{
    accepts_removal_request, matches_removal_observation, removal_operation_rule,
    same_removal_receipt, same_workspace_writer, supports_removal_protocol, RemovalWriter,
};
use cma_sandbox_contract::workspace_removal::validation::{removal_digest_has_one_answer, removal_request_rule};
use vstd::prelude::*;

verus! {

pub fn check_workspace_writer(left: RemovalWriter<'_>, right: RemovalWriter<'_>)
    requires left.sandbox_id@ == right.sandbox_id@,
        left.generation == right.generation,
        left.home_identity@ == right.home_identity@,
        left.boot_id@ != right.boot_id@,
        left.installation_ready == right.installation_ready,
        left.credential_ready == right.credential_ready,
        left.restore_pending == right.restore_pending,
{
    let result = same_workspace_writer(left, right);
    assert(!result); // checks workspace_writer_rule with workspace_removal_client::check_workspace_writer in workspace_removal::workspace_removal_requires_live_authority_and_exact_canonical_operation
}

pub fn check_removal_protocol() {
    let supported = supports_removal_protocol(1);
    assert(supported); // checks removal_protocol_rule with workspace_removal_client::check_removal_protocol in workspace_removal::workspace_removal_requires_live_authority_and_exact_canonical_operation
    let unavailable = supports_removal_protocol(0);
    assert(!unavailable);
}

pub fn check_removal_request(operation: &[u8], workspace: &[u8])
    requires removal_operation_rule(operation@, workspace@),
{
    let exact = accepts_removal_request(true, true, false, operation, workspace,
        || -> (result: bool) ensures result { true });
    assert(exact);
    let pending = accepts_removal_request(true, true, true, operation, workspace,
        || -> (result: bool) ensures result { true });
    assert(!pending); // checks removal_request_rule with workspace_removal_client::check_removal_request in workspace_removal::workspace_removal_requires_live_authority_and_exact_canonical_operation
    let other_digest = accepts_removal_request(true, true, false, operation, workspace,
        || -> (result: bool) ensures !result { false });
    assert(!other_digest);
}

pub fn check_removal_receipt(operation: &str, digest: &str, workspace: &str, other: &str)
    requires workspace@ != other@,
{
    let rejected = same_removal_receipt((operation, digest, workspace), (operation, digest, other));
    assert(!rejected); // checks removal_receipt_rule with workspace_removal_client::check_removal_receipt in workspace_removal::workspace_removal_requires_live_authority_and_exact_canonical_operation
    let accepted = same_removal_receipt((operation, digest, workspace), (operation, digest, workspace));
    assert(accepted);
}

pub fn check_removal_observation(boot: &str, stale_boot: &str, digest: &str, other_digest: &str)
    requires boot@ != stale_boot@, digest@ != other_digest@,
{
    let exact = ("operation", digest, "workspace");
    let original = RemovalWriter {
        sandbox_id: "sandbox",
        generation: 2,
        home_identity: "home",
        boot_id: boot,
        installation_ready: true,
        credential_ready: true,
        restore_pending: false,
    };
    let stale = RemovalWriter { boot_id: stale_boot, ..original };
    let wrong_writer = matches_removal_observation(stale, RemovalWriter { ..original }, exact, exact);
    assert(!wrong_writer); // checks removal_observation_rule with workspace_removal_client::check_removal_observation in workspace_removal::removal_observation_requires_both_current_writer_and_exact_receipt
    let wrong_receipt = matches_removal_observation(
        RemovalWriter { ..original }, RemovalWriter { ..original },
        ("operation", other_digest, "workspace"), exact,
    );
    assert(!wrong_receipt);
    let matches = matches_removal_observation(RemovalWriter { ..original }, original, exact, exact);
    assert(matches);
}

#[verifier::prophetic]
proof fn accepts_removal_request_has_one_answer<F: FnOnce() -> bool>(
    installation_ready: bool, credential_ready: bool, restore_pending: bool, operation: &[u8], workspace: &[u8], digest_current: F, one: bool, other: bool,
)
    requires
        removal_digest_has_one_answer(installation_ready, credential_ready, restore_pending, digest_current),
        removal_request_rule(
        installation_ready, credential_ready, restore_pending, operation, workspace, digest_current, one,
    ),
        removal_request_rule(
        installation_ready, credential_ready, restore_pending, operation, workspace, digest_current, other,
    ),
    ensures
        one == other,
{
}

}
