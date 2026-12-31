use crate::enforcement::exact_bytes;
use crate::filesystem_rules::PathPart;
use crate::ledger_descriptor::descriptor_path_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationStep<Path> {
    Hold,
    InspectTemporary(Path),
    InspectDatabase(Path),
}

// Rule — Qualify one existing database and decide if the temporary manifest must be observed first.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_layout_rule(staged, committed, published, stage, live, result),
))]
pub fn publication_layout<Path>(
    staged: bool,
    committed: bool,
    published: bool,
    stage: Path,
    live: Path,
) -> PublicationStep<Path> {
    if staged == published || (staged && committed) {
        return PublicationStep::Hold;
    }
    if staged {
        PublicationStep::InspectTemporary(stage)
    } else if committed {
        PublicationStep::InspectTemporary(live)
    } else {
        PublicationStep::InspectDatabase(live)
    }
}

// Rule — Permit only the exact observed filename present in the caller's allowlist.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == publication_entry_rule(name@, allowed@),
))]
pub fn publication_entry(name: &[u8], allowed: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= allowed.len(),
            forall |prior: int| 0 <= prior < index ==> !crate::enforcement::same_bytes(name@, #[trigger] allowed@[prior].spec_bytes()),
        decreases allowed.len() - index,
    ))]
    while index < allowed.len() {
        if exact_bytes(name, allowed[index].as_bytes()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(crate::enforcement::same_bytes(name@, allowed@[index as int].spec_bytes()));
                assert(exists |i: int| 0 <= i < allowed@.len()
                    && crate::enforcement::same_bytes(name@, #[trigger] allowed@[i].spec_bytes()));
            }
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Consume the fresh intent only at the supplied path and only after exact read-back.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_consumption_rule(path, observed@, intended@, result),
))]
pub fn publication_consumption<Path>(path: Path, observed: &[u8], intended: &[u8]) -> Option<Path> {
    if exact_bytes(observed, intended) {
        Some(path)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConversionManifestStep {
    Keep,
    RestorePrefix,
    Hold,
}

// Rule — Keep complete manifest bytes, restore a strict prefix and refuse foreign contents.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures conversion_manifest_rule(observed@, target@, result),
))]
pub fn conversion_manifest(observed: &[u8], target: &[u8]) -> ConversionManifestStep {
    if exact_bytes(observed, target) {
        return ConversionManifestStep::Keep;
    }
    if crate::enforcement::bytes_at(target, observed, 0) {
        ConversionManifestStep::RestorePrefix
    } else {
        ConversionManifestStep::Hold
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationBarrier {
    VerifyExisting,
    HoldMissing,
    AwaitPublication,
}

// Rule — Existing markers require verification, and a committed publication cannot omit one.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures publication_barrier_rule(observed, committed, step),
))]
pub fn publication_barrier(observed: bool, committed: bool) -> PublicationBarrier {
    if observed {
        PublicationBarrier::VerifyExisting
    } else if committed {
        PublicationBarrier::HoldMissing
    } else {
        PublicationBarrier::AwaitPublication
    }
}

// Rule — The retained digest, when supplied, must match the inspected database exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == publication_digest_rule(retained, observed),
))]
pub fn publication_digest(retained: Option<&[u8]>, observed: Option<&[u8]>) -> bool {
    match (retained, observed) {
        (None, _) => true,
        (Some(retained), Some(observed)) => exact_bytes(retained, observed),
        (Some(_), None) => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConversionDatabases<Path> {
    pub source: Path,
    pub target: Path,
    pub retire_source_to: Option<Path>,
    pub publish_target_to: Option<Path>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConversionRecovery<Path> {
    Hold,
    InspectTemporary { source: Path, target: Path },
    VerifyPredecessor(ConversionDatabases<Path>),
}

// Rule — Select the first manifest observation and the only remaining database moves.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures conversion_recovery_rule(
        retired, staged, live, old_path, stage_path, live_path,
        manifest@, target@, plan,
    ),
))]
pub fn conversion_recovery<Path: Copy>(
    retired: bool,
    staged: bool,
    live: bool,
    old_path: Path,
    stage_path: Path,
    live_path: Path,
    manifest: &[u8],
    target: &[u8],
) -> ConversionRecovery<Path> {
    if (!retired && (!staged || !live)) || (retired && staged == live) {
        return ConversionRecovery::Hold;
    }
    if exact_bytes(manifest, target) {
        return if retired && !staged {
            ConversionRecovery::InspectTemporary {
                source: old_path,
                target: live_path,
            }
        } else {
            ConversionRecovery::Hold
        };
    }
    ConversionRecovery::VerifyPredecessor(ConversionDatabases {
        source: if retired { old_path } else { live_path },
        target: if staged { stage_path } else { live_path },
        retire_source_to: if retired { None } else { Some(old_path) },
        publish_target_to: if staged { Some(live_path) } else { None },
    })
}

// Rule — A published conversion intent cannot be replaced by a private one.
#[cfg_attr(verus_keep_ghost, verus_spec(paths =>
    ensures conversion_intent_paths_rule(published, temporary, destination, paths),
))]
pub fn conversion_intent_paths<Path>(
    published: bool,
    temporary: Path,
    destination: Path,
) -> Option<(Path, Path)> {
    if published {
        None
    } else {
        Some((temporary, destination))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationDescriptor<'a> {
    pub version: u8,
    pub store: &'a [u8],
    pub sandbox: &'a [u8],
    pub home: &'a [u8],
    pub state_root: Vec<PathPart<'a>>,
    pub home_root: Vec<PathPart<'a>>,
    pub transfer_root: Vec<PathPart<'a>>,
    pub born: u64,
    pub admission: &'a [u8],
    pub pages: u32,
    pub predecessor: Option<(u64, &'a [u8])>,
}

// Rule — A selected publication can resume only the exact descriptor bound by the intent.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures matches == publication_descriptor_rule(observed, expected),
))]
pub fn publication_descriptor_matches(
    observed: &PublicationDescriptor<'_>,
    expected: &PublicationDescriptor<'_>,
) -> bool {
    observed.version == expected.version
        && exact_bytes(observed.store, expected.store)
        && exact_bytes(observed.sandbox, expected.sandbox)
        && exact_bytes(observed.home, expected.home)
        && descriptor_path_matches(
            observed.state_root.as_slice(),
            expected.state_root.as_slice(),
        )
        && descriptor_path_matches(observed.home_root.as_slice(), expected.home_root.as_slice())
        && descriptor_path_matches(
            observed.transfer_root.as_slice(),
            expected.transfer_root.as_slice(),
        )
        && observed.born == expected.born
        && exact_bytes(observed.admission, expected.admission)
        && observed.pages == expected.pages
        && match (observed.predecessor, expected.predecessor) {
            (None, None) => true,
            (Some((generation, digest)), Some((expected_generation, expected_digest))) => {
                generation == expected_generation && exact_bytes(digest, expected_digest)
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationEntry<Path> {
    Existing(Path),
    Missing(Path),
}

// Rule — Existing publication entries are inspected, while missing entries may be created.
#[cfg_attr(verus_keep_ghost, verus_spec(entry =>
    ensures observed_publication_entry_rule(present, path, entry),
))]
pub fn observed_publication_entry<Path>(present: bool, path: Path) -> PublicationEntry<Path> {
    if present {
        PublicationEntry::Existing(path)
    } else {
        PublicationEntry::Missing(path)
    }
}
