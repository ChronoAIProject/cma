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
        DeleteReceiptRead::Subject { status, deleted_at, expected, row } => {
            &&& (action is ReadStored || action is Refuse)
            &&& delete_receipt_subject_result(status, deleted_at, expected, row, action is ReadStored)
        },
        DeleteReceiptRead::Stored { lease, marker, revision, kind } => {
            match (lease, marker, kind) {
                (Some(lease), Some(marker), Some(kind)) => {
                    let exact = !(action is Refuse);
                    let undispatched = kind matches Some(tag) && tag@ == "undispatched"@;
                    let offline = kind matches Some(tag) && tag@ == "offline"@;
                    &&& delete_receipt_marker_result(lease, revision, marker, exact)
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
                    DeleteReceiptAction::Accept => delete_receipt_next_result(evidence, agent, fence, DeleteReceiptNext::Accept),
                    DeleteReceiptAction::ReadJournal => delete_receipt_next_result(evidence, agent, fence, DeleteReceiptNext::VerifyEmptyJournal),
                    DeleteReceiptAction::DerivePurgeKey(key) => delete_receipt_next_result(evidence, agent, fence, DeleteReceiptNext::VerifyPurgeKey(key)),
                    _ => action is Refuse,
                },
                None => action is Refuse,
            }
        },
        DeleteReceiptRead::Journal { lifecycle_origin, runtime, markers, arrays } => {
            let empty_runtime = exists |empty: bool| #[trigger] agent_runtime_effects_rule(lifecycle_origin, runtime, empty) && empty;
            let empty_journal = exists |empty: bool| #[trigger] empty_effect_journal_evidence(markers@, arrays@, empty) && empty;
            &&& (action is Accept <==> empty_runtime && empty_journal)
            &&& (action is Accept || action is Refuse)
        },
        DeleteReceiptRead::PurgeKey { received, expected } => {
            &&& (action is Accept ==> received@ == expected@)
            &&& (received@ == expected@ ==> action is Accept)
            &&& (action is Accept || action is Refuse)
        },
    }
}

}
