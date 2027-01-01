use cma_ops::catalog_export_command_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_catalog_route() {
    let exact_arguments = ["--home-backup-catalog-export".to_string()];
    let exact = catalog_route(&exact_arguments);
    let empty = catalog_route(&[]);
    proof {
        assert(exact_arguments@[0]@ == "--home-backup-catalog-export"@);
        assert(catalog_prefix(exact_arguments@[0]@));
        assert(exists |i:int| 0 <= i < exact_arguments@.len() && catalog_prefix((#[trigger] exact_arguments@[i])@)) by {
            assert(catalog_prefix(exact_arguments@[0]@));
        }
    }
    assert(exact && !empty); // checks catalog_route_rule with catalog_export_command_client::check_catalog_route in catalog_export_command_boundary::catalog_arguments_distinguish_routing_from_admission
}

pub fn check_catalog_invocation() {
    proof { reveal_strlit("--home-backup-catalog-export"); reveal_strlit("--home-backup-catalog-export-extra"); }
    let exact_arguments = ["--home-backup-catalog-export".to_string(), "output".to_string()];
    let longer_arguments = ["--home-backup-catalog-export-extra".to_string(), "output".to_string()];
    let exact = catalog_invocation(&exact_arguments);
    let longer = catalog_invocation(&longer_arguments);
    assert((exact matches Ok(output) && output@ == "output"@) && (longer matches Err(error) && error@ == "catalog_export_usage"@)); // checks catalog_invocation_rule with catalog_export_command_client::check_catalog_invocation in catalog_export_command_boundary::catalog_arguments_distinguish_routing_from_admission
}

pub fn check_catalog_hex() {
    let exact = catalog_hex(&[b'1', b'a', b'9', b'f'], 4);
    let upper = catalog_hex(&[b'1', b'A', b'9', b'f'], 4);
    let long = catalog_hex(&[b'1', b'a', b'9', b'f', b'0'], 4);
    assert(exact && !upper && !long); // checks catalog_hex_rule with catalog_export_command_client::check_catalog_hex in catalog_export_command_boundary::catalog_identity_checks_both_raw_fixed_width_fields
}

pub fn check_catalog_identity(source: &[u8], executable: &[u8]) {
    let result = catalog_identity(source, executable);
    assert(result is Ok ==> source@.len() == 40 && executable@.len() == 64);
    let exact = catalog_identity(&[b'a'; 40], &[b'0'; 64]);
    let short = catalog_identity(&[b'a'], &[b'0'; 64]);
    assert(exact is Ok && (short matches Err(error) && error@ == "catalog_export_identity_required"@)); // checks catalog_identity_rule with catalog_export_command_client::check_catalog_identity in catalog_export_command_boundary::catalog_identity_checks_both_raw_fixed_width_fields
}

pub fn check_catalog_executable_step() {
    let done = catalog_executable_step(536_870_912, 0);
    let last = catalog_executable_step(536_870_911, 1);
    let over = catalog_executable_step(536_870_912, 1);
    assert(done == Ok(None) && last == Ok(Some(536_870_912)) && (over matches Err(error) && error@ == "catalog_export_executable_unavailable"@)); // checks catalog_executable_step_rule with catalog_export_command_client::check_catalog_executable_step in catalog_export_command_boundary::catalog_size_and_timeout_keep_the_original_limits
}

pub fn check_catalog_destination() {
    let accepted = catalog_destination(true, true);
    let existing = catalog_destination(true, false);
    let alias = catalog_destination(false, true);
    assert(accepted is Ok && (existing matches Err(error) && error@ == "catalog_export_private_new_file_required"@) && (alias matches Err(error) && error@ == "catalog_export_private_new_file_required"@)); // checks catalog_destination_rule with catalog_export_command_client::check_catalog_destination in catalog_export_command_boundary::catalog_destination_and_retained_inode_are_checked
}

pub fn check_catalog_artifact_size(size: usize) {
    let result = catalog_artifact_size(size);
    assert((result is Ok) == (size <= 16_777_216)); // checks catalog_artifact_size_rule with catalog_export_command_client::check_catalog_artifact_size in catalog_export_command_boundary::catalog_size_and_timeout_keep_the_original_limits
    let last = catalog_artifact_size(16_777_216);
    let over = catalog_artifact_size(16_777_217);
    assert(last is Ok && (over matches Err(error) && error@ == "catalog_export_output_invalid"@));
}

pub fn check_catalog_payload_digest() {
    proof { reveal_strlit("digest"); reveal_strlit("anything"); }
    let accepted = catalog_payload_digest(Some("digest"), "digest");
    let other = catalog_payload_digest(Some("anything"), "digest");
    let absent = catalog_payload_digest(None, "digest");
    assert(accepted is Ok && (other matches Err(error) && error@ == "catalog_export_output_invalid"@) && (absent matches Err(error) && error@ == "catalog_export_output_invalid"@)); // checks catalog_payload_digest_rule with catalog_export_command_client::check_catalog_payload_digest in catalog_export_command_boundary::catalog_payload_and_readback_bind_exact_original_bytes
}

pub fn check_catalog_file() {
    assert((0o100600u32 & 511) == 384) by (bit_vector);
    let accepted = catalog_file(true, 0o100600, 1, (20, 30), (20, 30));
    let links = catalog_file(true, 0o100600, 2, (20, 30), (20, 30));
    let replaced = catalog_file(true, 0o100600, 1, (20, 30), (20, 31));
    assert(accepted is Ok && (links matches Err(error) && error@ == "catalog_export_publication_failed"@) && (replaced matches Err(error) && error@ == "catalog_export_publication_failed"@)); // checks catalog_file_rule with catalog_export_command_client::check_catalog_file in catalog_export_command_boundary::catalog_destination_and_retained_inode_are_checked
}

pub fn check_catalog_readback() {
    let exact = catalog_readback(&[b'a', b'b', b'c'], &[b'a', b'b', b'c']);
    let other = catalog_readback(&[b'a', b'b', b'd'], &[b'a', b'b', b'c']);
    let extra = catalog_readback(&[b'a', b'b', b'c', b'd'], &[b'a', b'b', b'c']);
    assert(exact is Ok && (other matches Err(error) && error@ == "catalog_export_publication_failed"@) && (extra matches Err(error) && error@ == "catalog_export_publication_failed"@)); // checks catalog_readback_rule with catalog_export_command_client::check_catalog_readback in catalog_export_command_boundary::catalog_payload_and_readback_bind_exact_original_bytes
}

pub fn check_catalog_effects() {
    let settings = catalog_command_effects();
    assert(settings.timeout_seconds == 75 && settings.selection_seconds == 5 && settings.connect_seconds == 5 && !settings.retry_reads && !settings.retry_writes && settings.app_name@ == "cma-home-backup-catalog-export"@ && settings.readback_bytes == 16_777_217); // checks catalog_command_effects_rule with catalog_export_command_client::check_catalog_effects in catalog_export_command_boundary::catalog_size_and_timeout_keep_the_original_limits
}

pub fn check_catalog_receipt(artifact: u8, payload: u8, run: u8, revision: u8, executable: u8, counts: u8) {
    let receipt = catalog_publication_receipt(artifact, payload, run, revision, executable, counts);
    assert(receipt.format.0@ == "format"@ && receipt.format.1@ == "home-backup-catalog-receipt-v1"@ && receipt.fields[0].0@ == "artifact_sha256"@ && receipt.fields[0].1 == artifact && receipt.fields[3].0@ == "source_revision_claim"@ && receipt.fields[3].1 == revision && receipt.fields[4].1 == executable && receipt.fields[5].1 == counts); // checks catalog_publication_receipt_rule with catalog_export_command_client::check_catalog_receipt in catalog_export_command_boundary::catalog_receipt_keeps_original_field_values
}
}
