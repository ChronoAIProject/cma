use cma_sandbox_contract::home_snapshot_authority::*;
use cma_runtime_wire::home_volume::volume_identifier_rule;
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use cma_runtime_wire::runtime_ledger_collection::bytes_less;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_snapshot_capture(id: &str, class: &str)
    requires snapshot_coordinate(id), snapshot_coordinate(class),
{
    let valid = snapshot_capture(1, id, class);
    let missing = snapshot_capture(0, id, class);
    assert(valid && !missing); // checks snapshot_capture_rule with home_snapshot_authority_client::check_snapshot_capture in boundary::home_snapshot_authority::capture_needs_a_number_and_two_exact_coordinates
}

pub fn check_snapshot_receipt(id: &str, reference: &str, generation: &str, digest: &str, other: &str)
    requires snapshot_coordinate(reference), snapshot_coordinate(generation), digest@ != other@,
{
    let exact = snapshot_receipt((id, digest), (id, digest), reference, generation);
    let changed = snapshot_receipt((id, other), (id, digest), reference, generation);
    assert(exact && !changed); // checks snapshot_receipt_rule with home_snapshot_authority_client::check_snapshot_receipt in boundary::home_snapshot_authority::receipt_must_bind_the_exact_capture_and_storage
}

pub fn check_snapshot_export(stamp: &str) {
    let present = snapshot_export(ExportObservation::Capture(Some(stamp)));
    let missing = snapshot_export(ExportObservation::Capture(None));
    let ready = snapshot_export(ExportObservation::Parsed { timestamp: true, ready: true, generation: 1 });
    let invalid = snapshot_export(ExportObservation::Parsed { timestamp: false, ready: true, generation: 1 });
    let early = snapshot_export(ExportObservation::Parsed { timestamp: true, ready: false, generation: 1 });
    let stale = snapshot_export(ExportObservation::Parsed { timestamp: true, ready: true, generation: 0 });
    assert(present == ExportStep::Parse(stamp) && missing is Invalid && ready is ValidateRoster && invalid is Invalid && early is Invalid && stale is Invalid); // checks snapshot_export_rule with home_snapshot_authority_client::check_snapshot_export in boundary::home_snapshot_authority::capture_timestamp_precedes_readiness_and_generation
}

pub fn check_snapshot_agent(name: &[u8], dot: &[u8], slash: &[u8], empty: &[u8])
    requires
        snapshot_agent_matches(name@),
        dot@.len() > 0, dot@[0] == b'.',
        slash@.len() > 1, slash@[1] == b'/',
        empty@.len() == 0,
{
    proof! { assert(!snapshot_agent_byte(slash@[1])); }
    let valid = snapshot_agent(name);
    let dot_refused = snapshot_agent(dot);
    let slash_refused = snapshot_agent(slash);
    let empty_refused = snapshot_agent(empty);
    assert(valid && !dot_refused && !slash_refused && !empty_refused); // checks snapshot_agent_rule with home_snapshot_authority_client::check_snapshot_agent in boundary::home_snapshot_authority::agent_names_keep_the_original_ascii_limits
}

pub fn check_snapshot_roster(first: &str, second: &str, x: &str, y: &str)
    requires
        snapshot_agent_matches(first.spec_bytes()), snapshot_agent_matches(second.spec_bytes()),
        volume_identifier_rule(x), volume_identifier_rule(y), x@ != y@,
        bytes_less(first.spec_bytes(), second.spec_bytes()),
        !bytes_less(second.spec_bytes(), first.spec_bytes()),
{
    let rows = [(first, x), (second, y)];
    let repeated = [(first, x), (second, x)];
    let reversed = [(second, x), (first, y)];
    proof! {
        assert(snapshot_roster_row(rows@, 0));
        assert(snapshot_roster_row(rows@, 1));
        assert(!snapshot_roster_row(repeated@, 1));
        assert(!snapshot_roster_row(reversed@, 1));
        assert(snapshot_roster_rule(rows@, true));
        assert(!snapshot_roster_rule(repeated@, true));
        assert(!snapshot_roster_rule(reversed@, true));
    }
    let valid = snapshot_roster(&rows);
    let duplicate = snapshot_roster(&repeated);
    let wrong_order = snapshot_roster(&reversed);
    let empty = snapshot_roster(&[]);
    assert(valid && !duplicate && !wrong_order && empty); // checks snapshot_roster_rule with home_snapshot_authority_client::check_snapshot_roster in boundary::home_snapshot_authority::a_roster_is_ordered_and_both_axes_are_distinct
}

pub fn check_snapshot_name(hash: &[u8], pod: &[u8], view: &[u8], archive: &[u8], absent: &[u8])
    requires
        snapshot_name_matches(HistoricalName::ExportPod, hash@, pod@),
        snapshot_name_matches(HistoricalName::SnapshotView, hash@, view@),
        snapshot_name_matches(HistoricalName::Archive, hash@, archive@),
        absent@.len() == 0,
{
    let pod_name = snapshot_name(HistoricalName::ExportPod, hash, pod);
    let view_name = snapshot_name(HistoricalName::SnapshotView, hash, view);
    let object_name = snapshot_name(HistoricalName::Archive, hash, archive);
    let mixed = snapshot_name(HistoricalName::ExportPod, hash, view);
    let short = snapshot_name(HistoricalName::Archive, absent, archive);
    assert(pod_name && view_name && object_name && !mixed && !short); // checks snapshot_name_rule with home_snapshot_authority_client::check_snapshot_name in boundary::home_snapshot_authority::each_destination_keeps_its_own_digest_width
}

pub fn check_snapshot_archive(digest: &str, reference: &str)
    requires
        provider_finality_digest_rule(digest.spec_bytes()),
        snapshot_name_matches(HistoricalName::Archive, digest.spec_bytes(), reference.spec_bytes()),
{
    let original = ExportArchive {
        stored_request: "request", computed_request: "request", snapshot_epoch: 3,
        archive_epoch: 3, resumed: true, archive_digest: digest, reference, bytes: 17 * 1024 * 1024 * 1024,
    };
    let valid = snapshot_archive(original);
    let empty = snapshot_archive(ExportArchive { bytes: 0, ..original });
    let oversized = snapshot_archive(ExportArchive { bytes: 17 * 1024 * 1024 * 1024 + 1, ..original });
    let held = snapshot_archive(ExportArchive { resumed: false, ..original });
    let stale = snapshot_archive(ExportArchive { archive_epoch: 2, ..original });
    assert(valid && !empty && !oversized && !held && !stale); // checks snapshot_archive_rule with home_snapshot_authority_client::check_snapshot_archive in boundary::home_snapshot_authority::archives_bind_the_original_request_epoch_and_byte_limit
}

pub fn check_snapshot_archive_roster(first: &str, second: &str, digest: &str)
    requires first@ != second@, provider_finality_digest_rule(digest.spec_bytes()),
{
    let expected = [(first, "a"), (second, "b")];
    let a = ConversationArchive { identity: (first, "a"), digest };
    let b = ConversationArchive { identity: (second, "b"), digest };
    let bound = [a, b];
    let reversed = [b, a];
    proof! {
        assert(archive_row_matches(expected@[0], bound@[0]));
        assert(archive_row_matches(expected@[1], bound@[1]));
        assert(!archive_row_matches(expected@[0], reversed@[0]));
        assert(snapshot_archive_roster_rule(expected@, bound@, true));
        assert(!snapshot_archive_roster_rule(expected@, reversed@, true));
    }
    let valid = snapshot_archive_roster(&expected, &bound);
    let wrong = snapshot_archive_roster(&expected, &reversed);
    let missing = snapshot_archive_roster(&expected, &[a]);
    let empty = snapshot_archive_roster(&[], &[]);
    assert(valid && !wrong && !missing && empty); // checks snapshot_archive_roster_rule with home_snapshot_authority_client::check_snapshot_archive_roster in boundary::home_snapshot_authority::each_archived_row_matches_the_original_in_order
}

pub fn check_snapshot_destination(hash: &str, pod: &str, view: &str, generation: &str, source: &str)
    requires
        snapshot_coordinate(generation), source@ != view@,
        snapshot_name_matches(HistoricalName::ExportPod, hash.spec_bytes(), pod.spec_bytes()),
        snapshot_name_matches(HistoricalName::SnapshotView, hash.spec_bytes(), view.spec_bytes()),
{
    let valid = snapshot_destination(SnapshotDestination::ExportPod, hash, hash, pod, generation);
    let other = snapshot_destination(SnapshotDestination::SnapshotView { source_volume: source }, hash, hash, view, generation);
    let same = snapshot_destination(SnapshotDestination::SnapshotView { source_volume: view }, hash, hash, view, generation);
    let invalid = snapshot_destination(SnapshotDestination::ExportPod, hash, hash, view, generation);
    assert(valid && other && !same && !invalid); // checks snapshot_destination_rule with home_snapshot_authority_client::check_snapshot_destination in boundary::home_snapshot_authority::a_snapshot_view_cannot_reuse_the_original_home
}

pub fn check_snapshot_attempt() {
    let missing = snapshot_attempt(0);
    let first = snapshot_attempt(1);
    let last = snapshot_attempt(u64::MAX);
    assert(!missing && first && last); // checks snapshot_attempt_rule with home_snapshot_authority_client::check_snapshot_attempt in boundary::home_snapshot_authority::only_numbered_attempts_can_run
}

pub fn check_snapshot_image(reference: &[u8], wrong: &[u8])
    requires
        snapshot_image_rule(reference@, true),
        wrong@.len() == reference@.len(),
        wrong@.len() > 72,
        wrong@[wrong@.len() - 1] == b'A',
{
    proof! { assert(!snapshot_hex_byte(b'A')); }
    let accepted = snapshot_image(reference);
    let rejected = snapshot_image(wrong);
    let short = snapshot_image(b"a@sha256:00");
    assert(accepted && !rejected && !short); // checks snapshot_image_rule with home_snapshot_authority_client::check_snapshot_image in boundary::home_snapshot_authority::export_images_require_a_pinned_repository_and_lowercase_hash
}

pub fn check_snapshot_encoded() {
    let encoded = snapshot_encoded::<u64, u8>(Ok(9));
    let failed = snapshot_encoded::<u64, u8>(Err(7));
    assert(encoded == Some(9) && failed is None); // checks snapshot_encoded_rule with home_snapshot_authority_client::check_snapshot_encoded in boundary::home_snapshot_authority::unsuccessful_serialization_cannot_supply_hash_input
}
}
