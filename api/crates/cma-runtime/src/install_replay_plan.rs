//! Plan installation journal recovery before applying filesystem changes.

use crate::enforcement::exact_bytes;
use crate::install_state_rules::{
    install_filename, install_reconcile, install_record_matches, install_replacement_request,
    InstallFile, InstallOutcomeView, InstallReconcile, InstallRecordView,
};

#[cfg(verus_keep_ghost)]
include!("install_replay_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallJournalLayout {
    Empty,
    DuplicateCanonical,
    MissingCanonical,
    Canonical(usize),
    Replacement { canonical: usize, latest: usize },
}

/// Locate the original and last replacement while rejecting any duplicate original.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_journal_layout_rule(entries@, result)))]
pub fn install_journal_layout(entries: &[InstallFile]) -> InstallJournalLayout {
    let mut canonical = None;
    let mut latest = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries@.len(),
            scan_install_canonical(entries@, index as int, canonical),
            scan_install_replacement(entries@, index as int, latest),
        decreases entries@.len() - index,
    ))]
    while index < entries.len() {
        match entries[index] {
            InstallFile::Canonical => {
                if let Some(_first) = canonical {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(install_duplicate_canonical(entries@, _first as int, index as int));
                    }
                    return InstallJournalLayout::DuplicateCanonical;
                }
                canonical = Some(index);
            }
            InstallFile::Temporary => latest = Some(index),
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |first: int, second: int|
            !#[trigger] install_duplicate_canonical(entries@, first, second) by {
            if install_duplicate_canonical(entries@, first, second) {
                assert(is_canonical_install_entry(entries@, first));
                assert(is_canonical_install_entry(entries@, second));
                assert(first == canonical.unwrap() && second == canonical.unwrap());
            }
        }
        if let Some(first) = canonical {
            assert(is_canonical_install_entry(entries@, first as int));
        }
        if latest.is_none() && entries@.len() > 0 {
            assert(is_canonical_install_entry(entries@, 0));
            assert(canonical == Some(0usize));
            if entries@.len() > 1 {
                assert(is_canonical_install_entry(entries@, 1));
                assert(canonical == Some(1usize));
            }
        }
    }
    match (canonical, latest) {
        (None, None) => InstallJournalLayout::Empty,
        (None, Some(_)) => InstallJournalLayout::MissingCanonical,
        (Some(canonical), None) => InstallJournalLayout::Canonical(canonical),
        (Some(canonical), Some(latest)) => InstallJournalLayout::Replacement { canonical, latest },
    }
}

/// A replacement requires a terminal execution outcome bound to the canonical installation request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_candidate_rule(current, replacement, result)))]
pub fn install_candidate_allowed(
    current: &InstallRecordView<'_>,
    replacement: &InstallRecordView<'_>,
) -> bool {
    use crate::admission::InstallPhase;
    let phase = match replacement.outcome {
        InstallOutcomeView::Started => InstallPhase::Started,
        InstallOutcomeView::Completed { .. } => InstallPhase::Completed,
        InstallOutcomeView::Failed { .. } => InstallPhase::Failed,
        InstallOutcomeView::Indeterminate => InstallPhase::Indeterminate,
        InstallOutcomeView::Inherited { .. } => InstallPhase::Inherited,
    };
    install_replacement_request(current.request, replacement.request, phase)
}

/// All temporary records must name the same request as the canonical record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires canonical < records.len(), ensures install_candidates_rule(records@, canonical, result)))]
pub fn install_candidates_allowed(records: &[InstallRecordView<'_>], canonical: usize) -> bool {
    let current = &records[canonical];
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant canonical < records@.len(), *current == records@[canonical as int],
            index <= records@.len(),
            forall|i: int| 0 <= i < index && i != canonical ==>
                allowed_install_candidate(*current, #[trigger] records@[i]),
        decreases records@.len() - index,
    ))]
    while index < records.len() {
        if index != canonical && !install_candidate_allowed(current, &records[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!allowed_install_candidate(records@[canonical as int], records@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    true
}

/// Every temporary record must agree in full with the last staged outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires canonical < records.len(), latest < records.len(), canonical != latest, ensures install_candidates_agree_rule(records@, canonical, latest, result)))]
pub fn install_candidates_agree(
    records: &[InstallRecordView<'_>],
    canonical: usize,
    latest: usize,
) -> bool {
    let replacement = &records[latest];
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant latest < records@.len(), *replacement == records@[latest as int],
            index <= records@.len(),
            forall |i: int| 0 <= i < index && i != canonical && i != latest
                ==> same_install_record(#[trigger] records@[i], *replacement),
        decreases records@.len() - index,
    ))]
    while index < records.len() {
        if index != canonical
            && index != latest
            && !install_record_matches(records[index], *replacement)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!same_install_record(records@[index as int], records@[latest as int]));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallationReplay {
    Promote { from: usize, keep: usize },
    DiscardDuplicate { remove: usize, keep: usize },
    MismatchedRequest,
    ConflictingReplacements,
    ConflictingCanonical,
}

/// Establish replacement admissibility and agreement before selecting a filesystem effect.
/// The layout rule supplies the canonical and latest indexes into the same scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires canonical < records.len(), latest < records.len(), canonical != latest, ensures installation_replay_rule(records@, canonical, latest, result)))]
pub fn installation_replay(
    records: &[InstallRecordView<'_>],
    canonical: usize,
    latest: usize,
) -> InstallationReplay {
    if !install_candidates_allowed(records, canonical) {
        return InstallationReplay::MismatchedRequest;
    }
    if !install_candidates_agree(records, canonical, latest) {
        return InstallationReplay::ConflictingReplacements;
    }
    match install_reconcile(records[canonical], records[latest]) {
        InstallReconcile::Promote => InstallationReplay::Promote {
            from: latest,
            keep: latest,
        },
        InstallReconcile::DiscardDuplicate => InstallationReplay::DiscardDuplicate {
            remove: latest,
            keep: canonical,
        },
        InstallReconcile::Conflict => InstallationReplay::ConflictingCanonical,
    }
}

/// Keep both chosen entries out of the stale-removal pass.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stale_install_entry_rule(index, canonical, latest, result)))]
pub fn stale_install_entry(index: usize, canonical: usize, latest: usize) -> bool {
    index != canonical && index != latest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallLink<E> {
    Created,
    Occupied,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InitialInstallPublication<E> {
    RemoveStage { published: bool },
    Report(E),
}

/// A successful or occupied canonical name consumes the staged intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_install_publication_rule(link, result)))]
pub fn initial_install_publication<E>(link: InstallLink<E>) -> InitialInstallPublication<E> {
    match link {
        InstallLink::Created => InitialInstallPublication::RemoveStage { published: true },
        InstallLink::Occupied => InitialInstallPublication::RemoveStage { published: false },
        InstallLink::Failed(error) => InitialInstallPublication::Report(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplacementInstallPublication<E> {
    Rename,
    VerifyRetainedStage,
    Report(E),
}

/// An occupied replacement name requires verification of the retained stage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replacement_install_publication_rule(link, result)))]
pub fn replacement_install_publication<E>(link: InstallLink<E>) -> ReplacementInstallPublication<E> {
    match link {
        InstallLink::Created => ReplacementInstallPublication::Rename,
        InstallLink::Occupied => ReplacementInstallPublication::VerifyRetainedStage,
        InstallLink::Failed(error) => ReplacementInstallPublication::Report(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallScanFile {
    LedgerMarker,
    RetirementMarker,
    State(InstallFile),
    Unknown,
}

/// Visit the two retention markers before classifying an ordinary journal entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_scan_file_rule(name@, ledger@, retirement@, result)))]
pub fn install_scan_file(name: &[u8], ledger: &[u8], retirement: &[u8]) -> InstallScanFile {
    if exact_bytes(name, ledger) {
        InstallScanFile::LedgerMarker
    } else if exact_bytes(name, retirement) {
        InstallScanFile::RetirementMarker
    } else {
        match install_filename(name) {
            Some(kind) => InstallScanFile::State(kind),
            None => InstallScanFile::Unknown,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallInspection<R> {
    Published(R),
    RecoveryPending,
}

/// A temporary file requires recovery before the inspection can return authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_inspection_rule(kind, record, result)))]
pub fn install_inspection<R>(kind: InstallFile, record: R) -> InstallInspection<R> {
    match kind {
        InstallFile::Canonical => InstallInspection::Published(record),
        InstallFile::Temporary => InstallInspection::RecoveryPending,
    }
}

/// A journal directory observation must be a directory with no symlink tag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_directory_rule(observed, result)))]
pub fn install_directory_allowed(observed: Option<(bool, bool)>) -> bool {
    matches!(observed, Some((true, false)))
}

/// Continue a legacy interrupted write only with its canonical Started request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_partial_request_rule(record, result)))]
pub fn install_partial_request<R, I>(record: crate::install_state_rules::InstallRecoveryInput<R, I>) -> Option<R> {
    match record {
        crate::install_state_rules::InstallRecoveryInput::Started(request) => Some(request),
        _ => None,
    }
}

/// A retained installation operation ID fits in 256 UTF-8 bytes, contains a
/// non-whitespace scalar, and contains no Unicode control character.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_operation_id_rule(operation, result)))]
pub fn install_operation_id_allowed(operation: &str) -> bool {
    if operation.as_bytes().len() > 256 {
        return false;
    }
    let mut nonblank = false;
    let mut control = false;
    let characters = operation.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        scalars =>
        invariant operation.spec_bytes().len() <= 256,
            install_id_scan(operation@,
            vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), nonblank, control),
        ensures operation.spec_bytes().len() <= 256,
            nonblank == install_id_nonblank(operation@, operation@.len() as int),
            control == install_id_control(operation@, operation@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len(),
    ))]
    for scalar in characters {
        nonblank |= !scalar.is_whitespace();
        // Unicode General Category Cc, used by Rust char::is_control.
        control |= matches!(scalar, '\u{0000}'..='\u{001f}' | '\u{007f}'..='\u{009f}');
    }
    nonblank && !control
}

/// Match the inherited installation receipt's complete identity and origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_inherited_receipt_rule(operation, request@, restore@, inherited, result)))]
pub fn install_inherited_receipt_allowed(operation: &str, request: &[u8], restore: &[u8], inherited: bool) -> bool {
    install_operation_id_allowed(operation)
        && crate::enforcement::lower_hex(request, 64)
        && crate::enforcement::lower_hex(restore, 64)
        && inherited
}

/// Match the stored digest to the digest computed from the current execution fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_request_digest_rule(stored@, computed@, result)))]
pub fn install_request_digest_matches(stored: &[u8], computed: &[u8]) -> bool {
    crate::enforcement::exact_bytes(stored, computed)
}
