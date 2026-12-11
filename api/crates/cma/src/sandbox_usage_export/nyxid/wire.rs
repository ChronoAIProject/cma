use super::*;
use serde::{Deserialize, Deserializer};

pub(super) fn capabilities(bytes: &[u8]) -> Result<(), TransportError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Capabilities {
        schema_versions: [u8; 2],
        receipt_version: u8,
        completeness_version: u8,
    }
    let value: Capabilities = serde_json::from_slice(bytes).map_err(|_| TransportError::Invalid)?;
    if value.schema_versions != [1, 2]
        || value.receipt_version != 1
        || value.completeness_version != 1
    {
        return Err(TransportError::Invalid);
    }
    Ok(())
}

fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(de: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(de)
}

pub(super) fn completeness(bytes: &[u8]) -> Result<CompletenessReceipt, TransportError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Status {
        Pending,
        Validated,
        Superseded,
        Rejected,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Validation {
        #[serde(rename = "status")]
        _status: Status,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Response {
        receipt: CompletenessReceipt,
        #[serde(rename = "validation")]
        _validation: Validation,
    }

    let response: Response = serde_json::from_slice(bytes).map_err(|_| TransportError::Invalid)?;
    if !contract::id(&response.receipt.statement_id)
        || !contract::text(&response.receipt.receipt_id, 256)
        || !contract::digest(&response.receipt.statement_digest)
        || contract::integer(&response.receipt.accepted_at_ms).is_err()
        || response.receipt.custody != "persisted"
    {
        return Err(TransportError::Invalid);
    }
    Ok(response.receipt)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptResponse {
    receipt: Receipt,
    #[serde(rename = "processing")]
    _processing: ProcessingObservation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessingObservation {
    #[serde(rename = "validation_status")]
    _validation_status: ValidationStatus,
    #[serde(rename = "validation_reason", deserialize_with = "nullable")]
    _validation_reason: Option<ValidationReason>,
    #[serde(rename = "owner_status")]
    _owner_status: OwnerStatus,
    #[serde(rename = "financial_status")]
    _financial_status: FinancialStatus,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ValidationStatus {
    Pending,
    WaitingForPredecessor,
    ValidationConflict,
    Validated,
    Rejected,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ValidationReason {
    HashChainConflict,
    StreamNotOpen,
    PredecessorMissing,
    SourceGap,
    InvalidEvidence,
    UnsupportedRevision,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum OwnerStatus {
    Resolved,
    Unresolved,
    OwnerUnresolved,
    OwnerErased,
    Rejected,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum FinancialStatus {
    Shadow,
    NonbillableShadow,
    Pending,
    Applied,
    Held,
}

pub(super) fn receipt(bytes: &[u8]) -> Result<Receipt, TransportError> {
    serde_json::from_slice::<ReceiptResponse>(bytes)
        .map(|response| response.receipt)
        .map_err(|_| TransportError::Invalid)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorPage {
    stream_id: String,
    contiguous_custody_sequence: String,
    #[serde(deserialize_with = "nullable")]
    custody_chain_head: Option<String>,
    contiguous_validated_sequence: String,
    #[serde(deserialize_with = "nullable")]
    validated_chain_head: Option<String>,
    highest_received_sequence: String,
    missing_ranges: Vec<MissingRange>,
    #[serde(deserialize_with = "nullable")]
    next_page: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MissingRange {
    first: String,
    last: String,
}

pub(super) fn cursor(
    bytes: &[u8],
    stream: &str,
) -> Result<(Cursor, Option<String>), TransportError> {
    let page: CursorPage = serde_json::from_slice(bytes).map_err(|_| TransportError::Invalid)?;
    let validated = contract::integer(&page.contiguous_validated_sequence)?;
    if (validated == 0) != page.validated_chain_head.is_none()
        || page
            .next_page
            .as_ref()
            .is_some_and(|value| !contract::text(value, 4096))
    {
        return Err(TransportError::Invalid);
    }
    let cursor = Cursor {
        stream_id: page.stream_id,
        contiguous_sequence: page.contiguous_custody_sequence,
        validated_sequence: page.contiguous_validated_sequence,
        highest_sequence: page.highest_received_sequence,
        head_digest: page.custody_chain_head,
        validated_head_digest: page.validated_chain_head,
        missing_ranges: page
            .missing_ranges
            .into_iter()
            .map(|range| contract::MissingRange {
                from: range.first,
                through: range.last,
            })
            .collect(),
    };
    cursor.validate(stream)?;
    Ok((cursor, page.next_page))
}
