//! Choose retained-ledger operations from observed identity and publication state.

use crate::enforcement::exact_bytes;
use crate::filesystem_rules::descriptor_identity_matches as inode_matches;
use crate::ledger_descriptor::LIVE_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_selection_spec.rs");

// Rule — Bind the acquired lock handle to the lock inode observed in its original slot.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures matched == guard_writer_rule(observed, held),
))]
pub fn guard_writer_matches(observed: [(u64, u64); 3], held: (u64, u64)) -> bool {
    inode_matches(observed[2].0, observed[2].1, held.0, held.1)
}

// Rule — Revalidate every originally observed inode before reading the descriptor.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures matched == guard_inode_set_rule(observed, original),
))]
pub fn guard_inode_set_matches(observed: [(u64, u64); 3], original: [(u64, u64); 3]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 3,
            forall |i: int| 0 <= i < index ==> #[trigger] observed@[i] == original@[i],
        decreases 3 - index,
    ))]
    while index < observed.len() {
        let (device, inode) = observed[index];
        let (original_device, original_inode) = original[index];
        if !inode_matches(device, inode, original_device, original_inode) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuardOpening {
    Hold,
    VerifyExisting,
    PublishSuccessor,
}

// Rule — Open only the admitted store and select a new barrier only at a later generation.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures guard_opening_rule(store, original, previous, born, configured, action),
))]
pub fn guard_opening(
    store: Option<&[u8]>,
    original: &[u8],
    previous: u64,
    born: u64,
    configured: u64,
) -> GuardOpening {
    let Some(store) = store else {
        return GuardOpening::Hold;
    };
    if !exact_bytes(store, original) || previous < born || previous > configured {
        GuardOpening::Hold
    } else if previous == configured {
        GuardOpening::VerifyExisting
    } else {
        GuardOpening::PublishSuccessor
    }
}

// Rule — The database directory is first. Every other guarded path is a singly linked regular file.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures accepted == guard_path_metadata_rule(slot, is_directory, is_file, links),
))]
pub fn guard_path_metadata(slot: usize, is_directory: bool, is_file: bool, links: u64) -> bool {
    if slot == 0 {
        is_directory
    } else {
        is_file && links == 1
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SelectionProbe {
    Conversion,
    Fresh,
    Manifest,
    Lock,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SelectionRoute {
    Inspect(SelectionProbe),
    ResumeConversion,
    ResumeFresh,
    OpenRetained,
    RecoverAborted,
    InspectUnpublished,
}

// Rule — Stop at the first present artifact. A missing artifact permits only the next observation.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures selection_route_rule(probe, present, route),
))]
pub fn selection_route(probe: SelectionProbe, present: bool) -> SelectionRoute {
    match (probe, present) {
        (SelectionProbe::Conversion, true) => SelectionRoute::ResumeConversion,
        (SelectionProbe::Conversion, false) => SelectionRoute::Inspect(SelectionProbe::Fresh),
        (SelectionProbe::Fresh, true) => SelectionRoute::ResumeFresh,
        (SelectionProbe::Fresh, false) => SelectionRoute::Inspect(SelectionProbe::Manifest),
        (SelectionProbe::Manifest, true) => SelectionRoute::OpenRetained,
        (SelectionProbe::Manifest, false) => SelectionRoute::Inspect(SelectionProbe::Lock),
        (SelectionProbe::Lock, true) => SelectionRoute::RecoverAborted,
        (SelectionProbe::Lock, false) => SelectionRoute::InspectUnpublished,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LedgerOpen<Descriptor, Writer, Pending> {
    Hold,
    Retained(Descriptor, Writer, Option<Pending>),
    Fresh(Option<Writer>),
    Legacy,
}

// Rule — A retained descriptor takes precedence over the fresh flag and requires its held writer.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures ledger_open_rule(descriptor, writer, pending, fresh, action),
))]
pub fn ledger_open<Descriptor, Writer, Pending>(
    descriptor: Option<Descriptor>,
    writer: Option<Writer>,
    pending: Option<Pending>,
    fresh: bool,
) -> LedgerOpen<Descriptor, Writer, Pending> {
    match descriptor {
        Some(descriptor) => match writer {
            Some(writer) => LedgerOpen::Retained(descriptor, writer, pending),
            None => LedgerOpen::Hold,
        },
        None if fresh => LedgerOpen::Fresh(writer),
        None => LedgerOpen::Legacy,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CONVERSION_INTENT: &str = ".mutation-ledger-ring.conversion.json";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const INTENT: &str = ".mutation-ledger-v2.fresh.json";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MANIFEST: &str = "mutation-ledger-v2.current.json";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LOCK: &str = "mutation-ledger-v2.lock";

// Rule — Bind every retained-state observation to its original filename.
#[cfg_attr(verus_keep_ghost, verus_spec(name =>
    ensures selection_probe_name_rule(probe, name),
))]
pub fn selection_probe_name(probe: SelectionProbe) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit(".mutation-ledger-ring.conversion.json");
        reveal_strlit(".mutation-ledger-v2.fresh.json");
        reveal_strlit("mutation-ledger-v2.current.json");
        reveal_strlit("mutation-ledger-v2.lock");
    }
    match probe {
        SelectionProbe::Conversion => CONVERSION_INTENT,
        SelectionProbe::Fresh => INTENT,
        SelectionProbe::Manifest => MANIFEST,
        SelectionProbe::Lock => LOCK,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnpublishedObservation {
    HomeAssigned(bool),
    BindingPresent(bool),
    TransferEmpty(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnpublishedStep {
    Legacy,
    InspectBinding,
    InspectTransfer,
    InspectState,
}

// Rule — Home assignment, absence of a binding and an empty transfer dir qualify the next read.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures unpublished_step_rule(observation, next),
))]
pub fn unpublished_step(observation: UnpublishedObservation) -> UnpublishedStep {
    match observation {
        UnpublishedObservation::HomeAssigned(true) => UnpublishedStep::InspectBinding,
        UnpublishedObservation::BindingPresent(false) => UnpublishedStep::InspectTransfer,
        UnpublishedObservation::TransferEmpty(true) => UnpublishedStep::InspectState,
        _ => UnpublishedStep::Legacy,
    }
}

// Rule — Select conversion for every retained format except the current indexed format.
#[cfg_attr(verus_keep_ghost, verus_spec(required =>
    ensures required == retained_version_rule(version),
))]
pub fn retained_version_requires_conversion(version: u8) -> bool {
    version != LIVE_VERSION
}

// Rule — A different device requests a diagnostic only after an earlier device has been observed.
#[cfg_attr(verus_keep_ghost, verus_spec(different =>
    ensures different == retained_device_difference_rule(previous, observed),
))]
pub fn retained_device_differs(previous: Option<u64>, observed: u64) -> bool {
    match previous {
        Some(previous) => previous != observed,
        None => false,
    }
}
