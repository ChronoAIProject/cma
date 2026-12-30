verus! {
use super::checked_source_result;

pub open spec fn reclaim_document_plan_result<T>(
    source: &DocumentSourceReservation,
    observed: ReclaimDocument<T>,
    result: Result<ReclaimDocumentPlan<T>, DocumentError>,
) -> bool {
    result == match observed {
        ReclaimDocument::Absent => Ok(ReclaimDocumentPlan::Return(None)),
        ReclaimDocument::Live { row, owner_hash } => {
            if owner_hash@ == source.owner_hash@ { Ok(ReclaimDocumentPlan::Return(Some(row))) }
            else { Err(DocumentError::Corrupt) }
        },
        ReclaimDocument::Audit { owner_hash } => {
            if owner_hash@ == source.owner_hash@ { Ok(ReclaimDocumentPlan::ReadTerminal) }
            else { Err(DocumentError::Corrupt) }
        },
    }
}

pub open spec fn require_reclaim_terminal_result(terminal: bool, result: Result<(), DocumentError>) -> bool {
    result == if terminal { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn upload_source_admission_result(
    source: &DocumentSourceReservation,
    bytes: Seq<u8>,
    result: Result<(), DocumentError>,
) -> bool {
    let reserved = checked_source_result(*source, Ok(()));
    result == if reserved && source.bytes == bytes.len() { Ok(()) } else { Err(DocumentError::Invalid) }
}
}
