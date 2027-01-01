use crate::runtime_startup_policy::image_matching::image_bytes_match_at_rule;

verus! {

pub open spec fn workspace_writer_rule(left: RemovalWriter<'_>, right: RemovalWriter<'_>) -> bool {
    left.sandbox_id@ == right.sandbox_id@
        && left.generation == right.generation
        && left.home_identity@ == right.home_identity@
        && left.boot_id@ == right.boot_id@
        && left.installation_ready == right.installation_ready
        && left.credential_ready == right.credential_ready
        && left.restore_pending == right.restore_pending
}

pub open spec fn removal_protocol_rule(version: u8) -> bool {
    version == 1
}

pub open spec fn removal_operation_rule(operation: Seq<u8>, workspace: Seq<u8>) -> bool {
    operation.len() == workspace.len() + 20
        && image_bytes_match_at_rule(operation, 0, seq![119u8, 111, 114, 107, 115, 112, 97, 99, 101, 58])
        && image_bytes_match_at_rule(operation, 10, workspace)
        && image_bytes_match_at_rule(operation, operation.len() as int - 10,
            seq![58u8, 114, 101, 109, 111, 118, 101, 58, 118, 49])
}

#[verifier::prophetic]
pub open spec fn removal_request_rule<F: FnOnce() -> bool>(
    installation_ready: bool,
    credential_ready: bool,
    restore_pending: bool,
    operation: &[u8],
    workspace: &[u8],
    digest_current: F,
    result: bool,
) -> bool {
    if installation_ready && credential_ready && !restore_pending
        && removal_operation_rule(operation@, workspace@) {
        digest_current.ensures((), result)
    } else {
        !result
    }
}

pub open spec fn removal_receipt_rule(observed: (&str, &str, &str), expected: (&str, &str, &str)) -> bool {
    observed.0@ == expected.0@ && observed.1@ == expected.1@ && observed.2@ == expected.2@
}

pub open spec fn removal_observation_rule(
    observed_writer: RemovalWriter<'_>,
    expected_writer: RemovalWriter<'_>,
    observed_receipt: (&str, &str, &str),
    expected_receipt: (&str, &str, &str),
) -> bool {
    workspace_writer_rule(observed_writer, expected_writer)
        && removal_receipt_rule(observed_receipt, expected_receipt)
}

#[verifier::prophetic]
pub open spec fn removal_digest_has_one_answer<F: FnOnce() -> bool>(
    installation_ready: bool, credential_ready: bool, restore_pending: bool, digest_current: F,
) -> bool {
    installation_ready && credential_ready && !restore_pending ==>
        (digest_current.requires(())
            && (digest_current.ensures((), true) || digest_current.ensures((), false))
            && !(digest_current.ensures((), true) && digest_current.ensures((), false)))
}

}
