use crate::enforcement::exact_bytes;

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
