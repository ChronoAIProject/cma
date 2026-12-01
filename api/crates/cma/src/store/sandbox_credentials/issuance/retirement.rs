//! Read historical inline retirement receipts for credential purge.

use crate::auth::keys::CredentialRetirementReceipt;
use crate::sandbox::{CredentialCustodyError, CredentialIssuance, IssuanceIdentity, IssuanceState};
use mongodb::bson::{self, Document};

use super::corrupt;

const RECEIPT: &str = "retirement_receipt";

fn matches(intent: &CredentialIssuance, receipt: &CredentialRetirementReceipt) -> bool {
    intent.state == IssuanceState::Unknown
        && matches!(&intent.identity, IssuanceIdentity::Prepared { request_digest, .. }
            if receipt.matches(&intent.operation_id, &intent.owner, request_digest))
}

pub(in crate::store::sandbox_credentials) fn decode_receipt(
    row: &Document,
    intent: &CredentialIssuance,
) -> Result<Option<CredentialRetirementReceipt>, CredentialCustodyError> {
    row.get(RECEIPT)
        .map(|value| {
            let receipt = bson::deserialize_from_bson(value.clone()).map_err(|_| corrupt())?;
            matches(intent, &receipt)
                .then_some(receipt)
                .ok_or_else(corrupt)
        })
        .transpose()
}
