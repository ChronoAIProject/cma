use super::terminal_receipt::{
    delete_receipt_marker_result, delete_receipt_next_result, delete_receipt_subject_result,
};
use crate::rules::empty_effect_journal_evidence;
use cma_sandbox_domain::agent_transition::agent_runtime_effects_rule;

verus! {

pub open spec fn delete_receipt_read_result(
    read: DeleteReceiptRead<'_>, action: DeleteReceiptAction<'_>,
) -> bool {
    match read {
        DeleteReceiptRead::Subject(subject) => {
            &&& (action is ReadStored || action is Refuse)
            &&& delete_receipt_subject_result(subject.status, subject.deleted_at, subject.expected, subject.row, action is ReadStored)
        },
        DeleteReceiptRead::Stored(stored) => {
            match (stored.lease, stored.marker, stored.kind) {
                (Some(lease), Some(marker), Some(kind)) => {
                    let exact = !(action is Refuse);
                    let undispatched = kind matches Some(tag) && tag@ == "undispatched"@;
                    let offline = kind matches Some(tag) && tag@ == "offline"@;
                    &&& delete_receipt_marker_result(lease, stored.revision, marker, exact)
                    &&& (action is ReadUndispatched <==> exact && undispatched)
                    &&& (action is ReadOffline <==> exact && !undispatched && offline)
                    &&& (action is DecodePurge <==> exact && !undispatched && !offline)
                },
                _ => action is Refuse,
            }
        },
        DeleteReceiptRead::Finality { evidence, agent, fence } => {
            match evidence {
                Some(evidence) => match action {
                    DeleteReceiptAction::Refuse => delete_receipt_next_result(evidence, agent, fence, DeleteReceiptNext::Refuse),
                    DeleteReceiptAction::CheckOffline => delete_receipt_next_result(evidence, agent, fence, DeleteReceiptNext::Accept),
                    DeleteReceiptAction::ReadJournal => delete_receipt_next_result(evidence, agent, fence, DeleteReceiptNext::VerifyEmptyJournal),
                    DeleteReceiptAction::DerivePurgeKey(key) => delete_receipt_next_result(evidence, agent, fence, DeleteReceiptNext::VerifyPurgeKey(key)),
                    _ => action is Refuse,
                },
                None => action is Refuse,
            }
        },
        DeleteReceiptRead::Complete { subject, stored, evidence, completion } => {
            match (stored.lease, stored.marker, stored.kind) {
                (Some(lease), Some(marker), Some(kind)) => {
                    let undispatched = kind matches Some(tag) && tag@ == "undispatched"@;
                    let offline = kind matches Some(tag) && tag@ == "offline"@;
                    let exact_subject = exists |exact: bool|
                        #[trigger] delete_receipt_subject_result(subject.status, subject.deleted_at, subject.expected, subject.row, exact) && exact;
                    let exact_marker = exists |exact: bool|
                        #[trigger] delete_receipt_marker_result(lease, stored.revision, marker, exact) && exact;
                    let empty_journal = completion matches DeleteReceiptCompletion::Journal { lifecycle_origin, runtime, markers, arrays }
                        && (exists |empty: bool| #[trigger] agent_runtime_effects_rule(lifecycle_origin, runtime, empty) && empty)
                        && (exists |empty: bool| #[trigger] empty_effect_journal_evidence(markers@, arrays@, empty) && empty);
                    let exact_offline = offline && completion is Offline
                        && (evidence matches DeleteReceiptEvidence::Offline { fields: 2, sandbox_fence: Some(fence) } && fence > 0);
                    let exact_undispatched = undispatched && evidence == (DeleteReceiptEvidence::Undispatched { fields: 1 }) && empty_journal;
                    let purge_coordinates = !undispatched && !offline
                        && (evidence matches DeleteReceiptEvidence::Purged { fence, slot, operation: _ }
                            && fence == lease.fence && slot@ == subject.expected.agent@);
                    let purge_key = (evidence, completion) matches (
                        DeleteReceiptEvidence::Purged { fence: _, slot: _, operation },
                        DeleteReceiptCompletion::PurgeKey { expected },
                    ) && operation@ == expected@;
                    let complete = exact_subject && exact_marker;
                    &&& (action is Accept ==> complete && (exact_offline || exact_undispatched || (purge_coordinates && purge_key)))
                    &&& (complete && (exact_offline || exact_undispatched || (purge_coordinates && purge_key)) ==> action is Accept)
                    &&& (action is Accept || action is Refuse)
                },
                _ => action is Refuse,
            }
        },
    }
}

}
