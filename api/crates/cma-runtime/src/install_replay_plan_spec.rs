use crate::enforcement::{lowercase_hex, same_bytes};
use crate::install_state_rules::{install_filename_rule, same_install_record, same_install_request};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn is_canonical_install_entry(entries: Seq<InstallFile>, index: int) -> bool {
        entries[index] == InstallFile::Canonical
    }

    pub open spec fn scan_install_canonical(entries: Seq<InstallFile>, count: int, seen: Option<usize>) -> bool {
        &&& (seen.is_some() ==> seen.unwrap() < count)
        &&& (forall|index: int| 0 <= index < count ==> (#[trigger] is_canonical_install_entry(entries, index)
            <==> seen.is_some() && index == seen.unwrap()))
    }

    pub open spec fn scan_install_replacement(entries: Seq<InstallFile>, count: int, latest: Option<usize>) -> bool {
        &&& (latest.is_some() ==> latest.unwrap() < count
            && !is_canonical_install_entry(entries, latest.unwrap() as int))
        &&& (forall|index: int| 0 <= index < count && (!latest.is_some() || latest.unwrap() < index)
            ==> #[trigger] is_canonical_install_entry(entries, index))
    }

    pub open spec fn install_duplicate_canonical(entries: Seq<InstallFile>, first: int, second: int) -> bool {
        0 <= first < second < entries.len()
            && is_canonical_install_entry(entries, first) && is_canonical_install_entry(entries, second)
    }

    pub open spec fn install_journal_layout_rule(entries: Seq<InstallFile>, result: InstallJournalLayout) -> bool {
        let duplicated = exists|first: int, second: int| install_duplicate_canonical(entries, first, second);
        &&& (result == InstallJournalLayout::DuplicateCanonical <==> duplicated)
        &&& (result == InstallJournalLayout::Empty <==> entries.len() == 0)
        &&& (result == InstallJournalLayout::MissingCanonical <==> entries.len() > 0
            && scan_install_canonical(entries, entries.len() as int, None))
        &&& match result {
            InstallJournalLayout::Canonical(index) => entries.len() == 1 && index == 0
                && is_canonical_install_entry(entries, index as int),
            InstallJournalLayout::Replacement { canonical, latest } =>
                scan_install_canonical(entries, entries.len() as int, Some(canonical))
                && scan_install_replacement(entries, entries.len() as int, Some(latest)),
            _ => true,
        }
    }

    pub open spec fn allowed_install_candidate(current: InstallRecordView, replacement: InstallRecordView) -> bool {
        !(replacement.outcome is Started) && current.request.is_some() && replacement.request.is_some()
            && same_install_request(current.request.unwrap(), replacement.request.unwrap())
    }

    pub open spec fn install_candidate_rule(current: &InstallRecordView, replacement: &InstallRecordView, result: bool) -> bool {
        result <==> allowed_install_candidate(*current, *replacement)
    }

    pub open spec fn install_candidates_rule(records: Seq<InstallRecordView>, canonical: usize, result: bool) -> bool {
        result <==> (forall|i: int| 0 <= i < records.len() && i != canonical
            ==> allowed_install_candidate(records[canonical as int], #[trigger] records[i]))
    }

    pub open spec fn install_candidates_agree_rule(records: Seq<InstallRecordView>, canonical: usize, latest: usize, result: bool) -> bool {
        result <==> (forall|i: int| 0 <= i < records.len() && i != canonical && i != latest
            ==> same_install_record(#[trigger] records[i], records[latest as int]))
    }

    pub open spec fn installation_replay_rule(records: Seq<InstallRecordView>, canonical: usize, latest: usize, result: InstallationReplay) -> bool {
        let current = records[canonical as int];
        let admitted = install_candidates_rule(records, canonical, true);
        let agreed = install_candidates_agree_rule(records, canonical, latest, true);
        let promote = current.outcome is Started;
        let duplicate = same_install_record(current, records[latest as int]);
        &&& (result == InstallationReplay::MismatchedRequest <==> !admitted)
        &&& (result == InstallationReplay::ConflictingReplacements <==> admitted && !agreed)
        &&& (result == InstallationReplay::ConflictingCanonical <==> admitted && agreed && !promote && !duplicate)
        &&& (result == (InstallationReplay::Promote { from: latest, keep: latest }) <==> admitted && agreed && promote)
        &&& (result == (InstallationReplay::DiscardDuplicate { remove: latest, keep: canonical }) <==> admitted && agreed && !promote && duplicate)
        &&& match result {
            InstallationReplay::Promote { from, keep } => from == latest && keep == latest,
            InstallationReplay::DiscardDuplicate { remove, keep } => remove == latest && keep == canonical,
            _ => true,
        }
    }

    pub open spec fn stale_install_entry_rule(index: usize, canonical: usize, latest: usize, result: bool) -> bool {
        result <==> index != canonical && index != latest
    }

    pub open spec fn initial_install_publication_rule<E>(link: InstallLink<E>, result: InitialInstallPublication<E>) -> bool {
        &&& (result == (InitialInstallPublication::RemoveStage { published: true }) <==> link is Created)
        &&& (result == (InitialInstallPublication::RemoveStage { published: false }) <==> link is Occupied)
        &&& (result is Report <==> link is Failed)
        &&& match result {
            InitialInstallPublication::Report(error) => link == InstallLink::Failed(error),
            _ => true,
        }
    }

    pub open spec fn replacement_install_publication_rule<E>(link: InstallLink<E>, result: ReplacementInstallPublication<E>) -> bool {
        &&& (result is Rename <==> link is Created)
        &&& (result is VerifyRetainedStage <==> link is Occupied)
        &&& (result is Report <==> link is Failed)
        &&& match result {
            ReplacementInstallPublication::Report(error) => link == InstallLink::Failed(error),
            _ => true,
        }
    }

    pub open spec fn install_scan_file_rule(name: Seq<u8>, ledger: Seq<u8>, retirement: Seq<u8>, result: InstallScanFile) -> bool {
        let ledger_marker = same_bytes(name, ledger);
        let retirement_marker = !ledger_marker && same_bytes(name, retirement);
        let journal = !ledger_marker && !retirement_marker;
        &&& (result is LedgerMarker <==> ledger_marker)
        &&& (result is RetirementMarker <==> retirement_marker)
        &&& (result is Unknown <==> journal && install_filename_rule(name, None))
        &&& match result {
            InstallScanFile::State(kind) => journal && install_filename_rule(name, Some(kind)),
            _ => true,
        }
    }

    pub open spec fn install_inspection_rule<R>(kind: InstallFile, record: R, result: InstallInspection<R>) -> bool {
        &&& (result is RecoveryPending <==> kind == InstallFile::Temporary)
        &&& (kind == InstallFile::Canonical ==> result == InstallInspection::Published(record))
    }

    pub open spec fn install_directory_rule(observed: Option<(bool, bool)>, result: bool) -> bool {
        result <==> observed == Some((true, false))
    }

    pub open spec fn install_partial_request_rule<R, I>(record: crate::install_state_rules::InstallRecoveryInput<R, I>, result: Option<R>) -> bool {
        match record {
            crate::install_state_rules::InstallRecoveryInput::Started(request) => result == Some(request),
            _ => result.is_none(),
        }
    }
    pub open spec fn install_id_nonblank(id: Seq<char>, count: int) -> bool {
        exists |i: int| 0 <= i < count && !(#[trigger] id[i]).is_whitespace()
    }

    pub open spec fn install_id_control(id: Seq<char>, count: int) -> bool {
        exists |i: int| 0 <= i < count && install_control_scalar(#[trigger] id[i])
    }

    pub open spec fn install_control_scalar(scalar: char) -> bool {
        scalar as u32 <= 0x1f || 0x7f <= scalar as u32 <= 0x9f
    }

    pub open spec fn install_id_scan(id: Seq<char>, remaining: Seq<char>, nonblank: bool, control: bool) -> bool {
        let consumed = id.len() - remaining.len();
        &&& 0 <= consumed <= id.len()
        &&& remaining =~= id.skip(consumed)
        &&& nonblank == install_id_nonblank(id, consumed)
        &&& control == install_id_control(id, consumed)
    }

    pub open spec fn install_operation_id_rule(id: &str, result: bool) -> bool {
        result <==> id.spec_bytes().len() <= 256
            && install_id_nonblank(id@, id@.len() as int)
            && !install_id_control(id@, id@.len() as int)
    }
    pub open spec fn install_inherited_receipt_rule(operation: &str, request: Seq<u8>, restore: Seq<u8>, inherited: bool, result: bool) -> bool {
        result <==> inherited && install_operation_id_rule(operation, true)
            && lowercase_hex(request, 64) && lowercase_hex(restore, 64)
    }
    pub open spec fn install_request_digest_rule(stored: Seq<u8>, computed: Seq<u8>, result: bool) -> bool {
        result <==> same_bytes(stored, computed)
    }
}
