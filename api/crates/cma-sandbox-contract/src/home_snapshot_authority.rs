//! Admission and historical identity for offline snapshot exports.

use cma_runtime_wire::home_snapshot_export::MAX_SNAPSHOT_EXPORT_CONVERSATIONS;
use cma_runtime_wire::provider_finality::digest;
use cma_runtime_wire::home_volume::identifier;
use cma_runtime_wire::runtime_ledger_collection::byte_order;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_snapshot_authority_spec.rs");

// Rule — An admitted capture has a numbered epoch and two bounded identities.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_capture_rule(epoch, capture, class, valid),
))]
pub fn snapshot_capture(epoch: u64, capture: &str, class: &str) -> bool {
    epoch != 0
        && capture.len() <= 253 && identifier(capture)
        && class.len() <= 253 && identifier(class)
}

// Rule — A snapshot names the exact original capture and digest. Both provider
// coordinates are mandatory and limited to 253 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_receipt_rule(capture, expected, reference, generation, valid),
))]
pub fn snapshot_receipt(
    capture: (&str, &str),
    expected: (&str, &str),
    reference: &str,
    generation: &str,
) -> bool {
    capture.0 == expected.0
        && capture.1 == expected.1
        && reference.len() <= 253 && identifier(reference)
        && generation.len() <= 253 && identifier(generation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ExportObservation<'a> {
    Capture(Option<&'a str>),
    Parsed { timestamp: bool, ready: bool, generation: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportStep<'a> {
    Parse(&'a str),
    ValidateRoster,
    Invalid,
}

// Rule — The original provider timestamp must be present and parse before
// readiness and a positive runtime generation can admit the roster.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures snapshot_export_rule(observation, step),
))]
pub fn snapshot_export(observation: ExportObservation<'_>) -> ExportStep<'_> {
    match observation {
        ExportObservation::Capture(Some(stamp)) => ExportStep::Parse(stamp),
        ExportObservation::Parsed { timestamp: true, ready: true, generation }
            if generation != 0 => ExportStep::ValidateRoster,
        _ => ExportStep::Invalid,
    }
}

// Rule — Every Agent id has a non-dot first byte and uses only the admitted
// ASCII alphabet within its 64-byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == snapshot_agent_matches(agent@),
))]
fn matches_snapshot_agent(agent: &[u8]) -> bool {
    if agent.is_empty() || agent.len() > 64 || agent[0] == b'.' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= agent.len(),
        0 < agent.len() <= 64, agent@[0] != b'.',
        forall |i: int| 0 <= i < index ==> snapshot_agent_byte(#[trigger] agent@[i]),
        decreases agent.len() - index,
    ))]
    while index < agent.len() {
        let byte = agent[index];
        if !matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'.' | b'_' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Validate the entire offered roster before capture. Strict Agent order
// gives distinct Agents. Conversation ids must also be distinct across Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_roster_rule(rows@, valid),
))]
pub fn snapshot_roster(rows: &[(&str, &str)]) -> bool {
    if rows.len() > MAX_SNAPSHOT_EXPORT_CONVERSATIONS {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows.len(), rows.len() <= MAX_SNAPSHOT_EXPORT_CONVERSATIONS,
        forall |i: int| 0 <= i < index ==> #[trigger] snapshot_roster_row(rows@, i),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let (agent, conversation) = rows[index];
        if !matches_snapshot_agent(agent.as_bytes()) || !identifier(conversation) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!snapshot_roster_row(rows@, index as int));
                assert(exists |i: int| 0 <= i < rows@.len() && !#[trigger] snapshot_roster_row(rows@, i));
            }
            return false;
        }
        if index > 0 && !byte_order(rows[index - 1].0.as_bytes(), agent.as_bytes()) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!snapshot_roster_row(rows@, index as int));
                assert(exists |i: int| 0 <= i < rows@.len() && !#[trigger] snapshot_roster_row(rows@, i));
            }
            return false;
        }
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            earlier <= index < rows.len(), rows@[index as int].1 == conversation,
            forall |j: int| 0 <= j < earlier ==> (#[trigger] rows@[j]).1@ != conversation@,
            decreases index - earlier,
        ))]
        while earlier < index {
            if rows[earlier].1 == conversation {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(rows@[earlier as int].1@ == conversation@);
                    assert(!snapshot_roster_row(rows@, index as int));
                    assert(exists |i: int| 0 <= i < rows@.len() && !#[trigger] snapshot_roster_row(rows@, i));
                }
                return false;
            }
            earlier += 1;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(snapshot_roster_row(rows@, index as int)); }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoricalName {
    Archive,
    ExportPod,
    SnapshotView,
}

// Both receipt rules use the exact name relation independently of the public
// wrapper. Archive, Pod and view names retain their original digest widths.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == snapshot_name_matches(kind, hash@, observed@),
))]
fn matches_snapshot_name(kind: HistoricalName, hash: &[u8], observed: &[u8]) -> bool {
    let (prefix, width, suffix): (&[u8], usize, &[u8]) = match kind {
        HistoricalName::Archive => (b"home-", 64, b".cma"),
        HistoricalName::ExportPod => (b"cma-export-", 48, b""),
        HistoricalName::SnapshotView => (b"cma-view-", 52, b""),
    };
    if hash.len() != 64 || observed.len() != prefix.len() + width + suffix.len()
        || !observed.starts_with(prefix) || !observed.ends_with(suffix)
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= width <= hash.len(), prefix.len() + width + suffix.len() == observed.len(),
        hash.len() == 64, width == snapshot_digest_width(kind),
        prefix@ == snapshot_prefix(kind), suffix@ == snapshot_suffix(kind),
        forall |i: int| 0 <= i < prefix.len() ==> #[trigger] observed@[i] == prefix@[i],
        forall |i: int| 0 <= i < suffix.len() ==> #[trigger] observed@[prefix.len() + width + i] == suffix@[i],
        forall |i: int| 0 <= i < index ==> #[trigger] observed@[prefix.len() + i] == hash@[i],
        decreases width - index,
    ))]
    while index < width {
        if observed[prefix.len() + index] != hash[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportArchive<'a> {
    pub stored_request: &'a str,
    pub computed_request: &'a str,
    pub snapshot_epoch: u64,
    pub archive_epoch: u64,
    pub resumed: bool,
    pub archive_digest: &'a str,
    pub reference: &'a str,
    pub bytes: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ConversationArchive<'a> {
    pub identity: (&'a str, &'a str),
    pub digest: &'a str,
}

// Rule — A bounded archive is named by its complete original hash and comes
// from the exact numbered snapshot with resumed writers.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_archive_rule(archive, valid),
))]
pub fn snapshot_archive(archive: ExportArchive<'_>) -> bool {
    archive.stored_request == archive.computed_request
        && archive.archive_epoch == archive.snapshot_epoch
        && archive.resumed
        && digest(archive.archive_digest)
        && matches_snapshot_name(HistoricalName::Archive, archive.archive_digest.as_bytes(), archive.reference.as_bytes())
        && archive.bytes > 0
        && archive.bytes <= 17 * 1024 * 1024 * 1024
}

// Rule — The archived conversations must name the complete original roster,
// in order, with one valid archive digest for every row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_archive_roster_rule(requested@, found@, valid),
))]
pub fn snapshot_archive_roster(
    requested: &[(&str, &str)],
    found: &[ConversationArchive<'_>],
) -> bool {
    if requested.len() != found.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= found.len() == requested.len(),
        forall |i: int| 0 <= i < index ==> #[trigger] archive_row_matches(requested@[i], found@[i]),
        decreases found.len() - index,
    ))]
    while index < found.len() {
        let actual = found[index];
        let expected = requested[index];
        if actual.identity.0 != expected.0 || actual.identity.1 != expected.1 || !digest(actual.digest) {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!archive_row_matches(requested@[index as int], found@[index as int])); }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(archive_row_matches(requested@[index as int], found@[index as int])); }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SnapshotDestination<'a> {
    ExportPod,
    SnapshotView { source_volume: &'a str },
}

// Rule — An export view must be distinct from the original live Home.
// Both destinations bind the same computed request and their own name.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_destination_rule(target, stored, computed, reference, generation, valid),
))]
pub fn snapshot_destination(
    target: SnapshotDestination<'_>,
    stored: &str,
    computed: &str,
    reference: &str,
    generation: &str,
) -> bool {
    if stored != computed {
        return false;
    }
    let valid = match target {
        SnapshotDestination::ExportPod =>
            matches_snapshot_name(HistoricalName::ExportPod, stored.as_bytes(), reference.as_bytes()),
        SnapshotDestination::SnapshotView { source_volume } =>
            matches_snapshot_name(HistoricalName::SnapshotView, stored.as_bytes(), reference.as_bytes())
                && reference != source_volume,
    };
    valid && generation.len() <= 253 && identifier(generation)
}

// Rule — A durable export job only uses a numbered attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(numbered =>
    ensures snapshot_attempt_rule(attempt, numbered),
))]
pub fn snapshot_attempt(attempt: u64) -> bool {
    attempt > 0
}

// Rule — Require a repository and the exact terminal @sha256: delimiter,
// followed by 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_image_rule(image@, valid),
))]
pub fn snapshot_image(image: &[u8]) -> bool {
    const TAIL: usize = 8 + 64;
    if image.len() <= TAIL || image.len() - TAIL > 512 {
        return false;
    }
    let repository = image.len() - TAIL;
    let delimiter = b"@sha256:";
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        offset <= delimiter.len(), repository + 72 == image.len(),
        delimiter@ == b"@sha256:"@,
        forall |i: int| 0 <= i < offset ==> #[trigger] image@[repository + i] == delimiter@[i],
        decreases delimiter.len() - offset,
    ))]
    while offset < delimiter.len() {
        if image[repository + offset] != delimiter[offset] {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(image@[repository + offset] != delimiter@[offset as int]);
                assert(image@[repository + offset] != (b"@sha256:"@)[offset as int]);
                assert(!snapshot_image_rule(image@, true));
            }
            return false;
        }
        offset += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 < repository <= 512, index <= repository, repository + 72 == image.len(),
        forall |i: int| 0 <= i < delimiter.len() ==> #[trigger] image@[repository + i] == delimiter@[i],
        forall |i: int| 0 <= i < index ==> snapshot_repository_byte(#[trigger] image@[i]),
        decreases repository - index,
    ))]
    while index < repository {
        let byte = image[index];
        if !matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'.' | b'/' | b'-' | b'_' | b':') {
            return false;
        }
        index += 1;
    }

    let mut index = repository + 8;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 < repository <= 512, repository + 72 == image.len(), repository + 8 <= index <= image.len(),
        forall |i: int| 0 <= i < delimiter.len() ==> #[trigger] image@[repository + i] == delimiter@[i],
        forall |i: int| 0 <= i < repository ==> snapshot_repository_byte(#[trigger] image@[i]),
        forall |i: int| repository + 8 <= i < index ==> snapshot_hex_byte(#[trigger] image@[i]),
        decreases image.len() - index,
    ))]
    while index < image.len() {
        let byte = image[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A serialization failure remains a refusal. Only the complete
// successfully encoded request may enter the existing hash framing.
#[cfg_attr(verus_keep_ghost, verus_spec(encoded =>
    ensures snapshot_encoded_rule(result, encoded),
))]
pub fn snapshot_encoded<T, E>(result: Result<T, E>) -> Option<T> {
    match result {
        Ok(bytes) => Some(bytes),
        Err(_) => None,
    }
}

// Rule — Archive, Pod and view names use their own framing and the original
// digest bytes. The Pod keeps 48 bytes and the view keeps 52.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_name_rule(kind, hash@, observed@, valid),
))]
pub fn snapshot_name(kind: HistoricalName, hash: &[u8], observed: &[u8]) -> bool {
    matches_snapshot_name(kind, hash, observed)
}

// Rule — A roster Agent must have a non-dot first byte, an admitted ASCII
// alphabet and between one and 64 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures snapshot_agent_rule(agent@, valid),
))]
pub fn snapshot_agent(agent: &[u8]) -> bool {
    matches_snapshot_agent(agent)
}
