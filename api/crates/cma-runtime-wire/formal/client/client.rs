use cma_runtime_wire::agent_sandbox::model::{dns_label, dns_label_rule};
use cma_runtime_wire::runtime_bootstrap::{pod_uid_rule, valid_pod_uid};
use cma_runtime_wire::runtime_status::home_identity_rule;
use cma_runtime_wire::valid_home_identity;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

spec fn expected_label(bytes: Seq<u8>) -> bool {
    let bad_end = bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-';
    let bad_byte = exists |i: int| 0 <= i < bytes.len()
        && !(b'a' <= #[trigger] bytes[i] <= b'z' || b'0' <= bytes[i] <= b'9' || bytes[i] == b'-');
    0 < bytes.len() < 64 && !bad_end && !bad_byte
}

pub fn check_dns_label(value: &str) {
    let accepted = dns_label(value);
    assert(accepted == expected_label(value.spec_bytes())); // checks dns_label_rule with check_dns_label in labels::dns_label_keeps_exact_label_grammar
}

pub fn check_pod_uid(value: &str) {
    let accepted = valid_pod_uid(value);
    assert(accepted == expected_label(value.spec_bytes())); // checks pod_uid_rule with check_pod_uid in labels::pod_uid_keeps_exact_label_grammar
}

pub fn check_home_identity(value: &str) {
    let accepted = valid_home_identity(value);
    let ghost bytes = value.spec_bytes();
    let ghost forbidden = exists |i: int| 0 <= i < bytes.len()
        && !(b'0' <= #[trigger] bytes[i] <= b'9' || b'A' <= bytes[i] <= b'Z'
            || b'a' <= bytes[i] <= b'z' || bytes[i] == b'-' || bytes[i] == b'_');
    assert(accepted == (bytes.len() == 43 && !forbidden)); // checks home_identity_rule with check_home_identity in labels::home_identity_keeps_exact_bytes_and_reexport
}

proof fn dns_label_byte_limits() {
    let limit = Seq::new(63, |_: int| b'z');
    assert(dns_label_rule(limit));
    assert(!dns_label_rule(limit.push(b'0')));
    assert(dns_label_rule(seq![b'0']));
    assert(!dns_label_rule(seq![]));
}

proof fn dns_label_byte_examples() {
    assert(dns_label_rule(seq![b'a', b'-', b'0']));
    assert(!dns_label_rule(seq![b'-', b'a']));
    assert(!dns_label_rule(seq![b'a', b'-']));
    assert(!dns_label_rule(seq![b'a', b'A', b'0']));
    assert(!dns_label_rule(seq![b'a', b'_', b'0']));
    assert(!dns_label_rule(seq![0xc3u8, 0xa9u8]));
}

proof fn pod_uid_byte_limits() {
    let limit = Seq::new(63, |_: int| b'0');
    assert(pod_uid_rule(limit));
    assert(!pod_uid_rule(limit.push(b'a')));
    assert(pod_uid_rule(seq![b'0']));
    assert(!pod_uid_rule(seq![]));
}

proof fn home_identity_byte_examples() {
    let home = Seq::new(43, |_: int| b'_');
    assert(home_identity_rule(home));
    assert(!home_identity_rule(home.drop_last()));
    assert(!home_identity_rule(home.push(b'0')));

    let accepted = home.update(0, b'-').update(42, b'Z');
    assert(home_identity_rule(accepted));
    let delimiter = home.update(42, b'/');
    assert(delimiter[42] == b'/');
    assert(!home_identity_rule(delimiter));
    let utf8 = home.update(0, 0xc3u8).update(1, 0xa9u8);
    assert(utf8[0] == 0xc3u8);
    assert(!home_identity_rule(utf8));
}

}

include!("scope_client.rs");

include!("browser_input_client.rs");

include!("desktop_header_client.rs");
include!("ledger_hex_client.rs");

include!("file_values_client.rs");

include!("provider_finality_client.rs");

include!("prompt_identity_client.rs");

include!("skill_install_selection_client.rs");

include!("receiver_lease_client.rs");

include!("bounded_text_client.rs");

include!("stale_turn_image_client.rs");

include!("canonical_uuid_client.rs");

include!("receiver_authority_client.rs");

include!("binding_rules_client.rs");

include!("browser_command_client.rs");

include!("collection_fields_client.rs");

include!("receiver_wrappers_client.rs");

include!("wire_workspace_client.rs");

include!("byte_sink_client.rs");
include!("agent_input_client.rs");

include!("receipt_validation_client.rs");

include!("reopen_receipt_client.rs");

include!("credential_route_client.rs");

include!("browser_validation_client.rs");

include!("remaining_identity_client.rs");

include!("fenced_client.rs");

include!("sandbox_owner_client.rs");

include!("stale_turn_evidence_client.rs");

include!("startup_access_client.rs");

include!("stale_turn_match_client.rs");

include!("relay_arguments_client.rs");

include!("recovery_commitment_client.rs");

include!("sandbox_receiver_lease_client.rs");

include!("runtime_status_client.rs");

mod home_request_equality_client;

mod home_volume_validation_client;
mod home_request_equality;

mod open_agent_plan_client;

mod startup_enrollment_request_client;
