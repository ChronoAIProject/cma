//! NyxID's response envelope for allocated usage custody.

use crate::{
    allocated_transport::{Cursor, Receipt, TransportError},
    nyxid_cursor_page_rules::{nyxid_decode, nyxid_missing_range, nyxid_page_input},
};
use serde::Deserialize;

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
    _validation_status: String,
    #[serde(rename = "validation_reason")]
    _validation_reason: Option<String>,
    #[serde(rename = "owner_status")]
    _owner_status: String,
    #[serde(rename = "financial_status")]
    _financial_status: String,
}

// formal: core — Decode the original Serde envelope and return its receipt or the first wire error. | nyxid_cursor_page_rules::nyxid_decode
pub fn receipt(bytes: &[u8]) -> Result<Receipt, TransportError> {
    let response = nyxid_decode(serde_json::from_slice::<ReceiptResponse>(bytes))?;
    Ok(response.receipt)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorPage {
    stream_id: String,
    contiguous_custody_sequence: String,
    custody_chain_head: Option<String>,
    contiguous_validated_sequence: String,
    validated_chain_head: Option<String>,
    highest_received_sequence: String,
    missing_ranges: Vec<MissingRange>,
    next_page: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MissingRange {
    first: String,
    last: String,
}

// formal: core — Return the first wire error before constructing and validating the ordered cursor. | nyxid_cursor_page_rules::nyxid_page_input
pub fn cursor(bytes: &[u8], stream: &str) -> Result<(Cursor, Option<String>), TransportError> {
    let page: CursorPage = nyxid_decode(serde_json::from_slice(bytes))?;
    nyxid_page_input(
        &page.contiguous_validated_sequence,
        page.validated_chain_head.as_deref(),
        page.next_page.as_deref(),
    )?;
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
            .map(|range| nyxid_missing_range(range.first, range.last))
            .collect(),
    };
    cursor.validate(stream)?;
    Ok((cursor, page.next_page))
}
