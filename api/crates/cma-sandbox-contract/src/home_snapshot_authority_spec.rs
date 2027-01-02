use cma_runtime_wire::home_volume::volume_identifier_rule;
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use cma_runtime_wire::runtime_ledger_collection::bytes_less;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn snapshot_coordinate(value: &str) -> bool {
    value.spec_bytes().len() <= 253 && volume_identifier_rule(value)
}

pub open spec fn snapshot_capture_rule(epoch: u64, capture: &str, class: &str, valid: bool) -> bool {
    valid <==> epoch > 0 && snapshot_coordinate(capture) && snapshot_coordinate(class)
}

pub open spec fn snapshot_receipt_rule(
    capture: (&str, &str), expected: (&str, &str), reference: &str, generation: &str, valid: bool,
) -> bool {
    valid <==> capture.0@ == expected.0@ && capture.1@ == expected.1@
        && snapshot_coordinate(reference) && snapshot_coordinate(generation)
}

pub open spec fn snapshot_export_rule(observation: ExportObservation<'_>, step: ExportStep<'_>) -> bool {
    match observation {
        ExportObservation::Capture(stamp) => match stamp {
            Some(value) => step == ExportStep::Parse(value),
            None => step is Invalid,
        },
        ExportObservation::Parsed { timestamp, ready, generation } => {
            let accepted = timestamp && ready && generation > 0;
            &&& (step is ValidateRoster <==> accepted)
            &&& (step is Invalid <==> !accepted)
        }
    }
}

pub open spec fn snapshot_agent_byte(value: u8) -> bool {
    48 <= value <= 57 || 65 <= value <= 90 || 97 <= value <= 122
        || value == b'.' || value == b'_' || value == b'-'
}

pub open spec fn snapshot_agent_matches(agent: Seq<u8>) -> bool {
    0 < agent.len() <= 64 && agent[0] != b'.'
        && forall |i: int| 0 <= i < agent.len() ==> snapshot_agent_byte(#[trigger] agent[i])
}

pub open spec fn snapshot_roster_row(rows: Seq<(&str, &str)>, index: int) -> bool {
    &&& snapshot_agent_matches(rows[index].0.spec_bytes())
    &&& volume_identifier_rule(rows[index].1)
    &&& index > 0 ==> bytes_less(rows[index - 1].0.spec_bytes(), rows[index].0.spec_bytes())
    &&& forall |j: int| 0 <= j < index ==> (#[trigger] rows[j]).1@ != rows[index].1@
}

pub open spec fn snapshot_roster_rule(rows: Seq<(&str, &str)>, valid: bool) -> bool {
    valid <==> rows.len() <= MAX_SNAPSHOT_EXPORT_CONVERSATIONS
        && forall |i: int| 0 <= i < rows.len() ==> #[trigger] snapshot_roster_row(rows, i)
}

pub open spec fn snapshot_prefix(kind: HistoricalName) -> Seq<u8> {
    match kind {
        HistoricalName::Archive => b"home-"@,
        HistoricalName::ExportPod => b"cma-export-"@,
        HistoricalName::SnapshotView => b"cma-view-"@,
    }
}

pub open spec fn snapshot_suffix(kind: HistoricalName) -> Seq<u8> {
    if kind is Archive { b".cma"@ } else { Seq::empty() }
}

pub open spec fn snapshot_digest_width(kind: HistoricalName) -> int {
    match kind {
        HistoricalName::Archive => 64,
        HistoricalName::ExportPod => 48,
        HistoricalName::SnapshotView => 52,
    }
}

pub open spec fn snapshot_name_matches(
    kind: HistoricalName, hash: Seq<u8>, observed: Seq<u8>,
) -> bool {
    let prefix = snapshot_prefix(kind);
    let suffix = snapshot_suffix(kind);
    let width = snapshot_digest_width(kind);
    hash.len() == 64 && observed.len() == prefix.len() + width + suffix.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] observed[i] == prefix[i])
        && (forall |i: int| 0 <= i < width ==> #[trigger] observed[prefix.len() + i] == hash[i])
        && (forall |i: int| 0 <= i < suffix.len() ==> #[trigger] observed[prefix.len() + width + i] == suffix[i])
}

pub open spec fn snapshot_archive_rule(archive: ExportArchive<'_>, valid: bool) -> bool {
    valid <==> archive.stored_request@ == archive.computed_request@
        && archive.archive_epoch == archive.snapshot_epoch && archive.resumed
        && provider_finality_digest_rule(archive.archive_digest.spec_bytes())
        && snapshot_name_matches(HistoricalName::Archive, archive.archive_digest.spec_bytes(), archive.reference.spec_bytes())
        && 0 < archive.bytes <= 17 * 1024 * 1024 * 1024
}

pub open spec fn archive_row_matches(expected: (&str, &str), observed: ConversationArchive<'_>) -> bool {
    &&& expected.0@ == observed.identity.0@
    &&& expected.1@ == observed.identity.1@
    &&& provider_finality_digest_rule(observed.digest.spec_bytes())
}

pub open spec fn snapshot_archive_roster_rule(
    requested: Seq<(&str, &str)>, found: Seq<ConversationArchive<'_>>, valid: bool,
) -> bool {
    valid <==> requested.len() == found.len()
        && forall |i: int| 0 <= i < found.len() ==> #[trigger] archive_row_matches(requested[i], found[i])
}

pub open spec fn snapshot_destination_rule(
    target: SnapshotDestination<'_>, stored: &str, computed: &str, reference: &str, generation: &str,
    valid: bool,
) -> bool {
    let name = match target {
        SnapshotDestination::ExportPod =>
            snapshot_name_matches(HistoricalName::ExportPod, stored.spec_bytes(), reference.spec_bytes()),
        SnapshotDestination::SnapshotView { source_volume } =>
            snapshot_name_matches(HistoricalName::SnapshotView, stored.spec_bytes(), reference.spec_bytes())
                && reference@ != source_volume@,
    };
    valid <==> stored@ == computed@ && name && snapshot_coordinate(generation)
}

pub open spec fn snapshot_attempt_rule(attempt: u64, numbered: bool) -> bool {
    numbered <==> attempt != 0
}

pub open spec fn snapshot_repository_byte(value: u8) -> bool {
    48 <= value <= 57 || 65 <= value <= 90 || 97 <= value <= 122
        || value == b'.' || value == b'/' || value == b'-' || value == b'_' || value == b':'
}

pub open spec fn snapshot_hex_byte(value: u8) -> bool {
    48 <= value <= 57 || 97 <= value <= 102
}

pub open spec fn snapshot_image_rule(image: Seq<u8>, valid: bool) -> bool {
    let repository = image.len() as int - 72;
    let delimiter = b"@sha256:"@;
    valid <==> 0 < repository <= 512
        && (forall |i: int| 0 <= i < repository ==> snapshot_repository_byte(#[trigger] image[i]))
        && (forall |i: int| 0 <= i < delimiter.len() ==> #[trigger] image[repository + i] == delimiter[i])
        && (forall |i: int| repository + 8 <= i < image.len() ==> snapshot_hex_byte(#[trigger] image[i]))
}

pub open spec fn snapshot_encoded_rule<T, E>(result: Result<T, E>, encoded: Option<T>) -> bool {
    &&& (encoded is None <==> result is Err)
    &&& (result matches Ok(bytes) ==> encoded == Some(bytes))
}

pub open spec fn snapshot_name_rule(
    kind: HistoricalName, hash: Seq<u8>, observed: Seq<u8>, valid: bool,
) -> bool {
    valid <==> snapshot_name_matches(kind, hash, observed)
}

pub open spec fn snapshot_agent_rule(agent: Seq<u8>, valid: bool) -> bool {
    valid <==> snapshot_agent_matches(agent)
}
}
