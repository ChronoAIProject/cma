use cma_operation_runner::fenced_timeout::provision_store_rules::{
    cold_home_replay, cold_publication_receipt_matches, ColdHomeAck, ColdHomeMarker,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn check_cold_publication_receipt(
    kind: MajorOpKind, current: u64, original: &str, returned: u64, reply: &str,
) {
    let result = cold_publication_receipt_matches(kind, current, original, returned, reply);
    let selected = cold_publication_receipt_matches(MajorOpKind::ProvisionSandbox, 9, "initial", 9, "initial");
    let wrong_key = cold_publication_receipt_matches(MajorOpKind::ProvisionSandbox, 9, "initial", 9, "replaced");
    let wrong_fence = cold_publication_receipt_matches(MajorOpKind::ProvisionSandbox, 9, "initial", 8, "initial");
    let wrong_kind = cold_publication_receipt_matches(MajorOpKind::ClaimPreparedSandbox, 9, "initial", 9, "initial");
    let ghost authorized = kind is ProvisionSandbox && returned == current && reply@ == original@;
    assert((result <==> authorized) && selected && !wrong_key && !wrong_fence && !wrong_kind); // checks cold_publication_receipt_result with provision_store_client::check_cold_publication_receipt in fenced_timeout::provision_store::bootstrap_receipt_keeps_the_original_key_and_current_fence
}

pub fn check_cold_home_replay(marker: ColdHomeMarker, acknowledgement: ColdHomeAck) {
    let ghost fully_qualified = marker is SingleSend && (acknowledgement matches ColdHomeAck::Qualified(exact) && exact);
    let route = cold_home_replay(marker, acknowledgement);
    let observe = cold_home_replay(ColdHomeMarker::Legacy, ColdHomeAck::Absent);
    let decode = cold_home_replay(ColdHomeMarker::Legacy, ColdHomeAck::Stored);
    let legacy = cold_home_replay(ColdHomeMarker::Legacy, ColdHomeAck::Decoded);
    let verify = cold_home_replay(ColdHomeMarker::SingleSend, ColdHomeAck::Decoded);
    let accepted = cold_home_replay(ColdHomeMarker::SingleSend, ColdHomeAck::Qualified(true));
    let refused = cold_home_replay(ColdHomeMarker::SingleSend, ColdHomeAck::Qualified(false));
    assert((route is Accept <==> fully_qualified) && observe is Observe && decode is Decode && legacy is Conflict && verify is VerifyOriginal && accepted is Accept && refused is Conflict); // checks cold_home_replay_result with provision_store_client::check_cold_home_replay in fenced_timeout::provision_store::home_replay_decodes_before_refusing_legacy_acknowledgements
}

}
