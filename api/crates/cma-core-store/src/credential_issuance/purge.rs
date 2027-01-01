//! Credential obligations must retain their owner through the purge transaction.

use layer2_core::sandbox::Sandbox;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Database,
};

use super::purge_rules::{
    credential_purge_issuance_owed, credential_purge_keys_owed, credential_purge_marked,
    credential_purge_rows_owed, IssuanceMarker, PurgeIssuance,
};
use super::rules::legacy_issuance_same_lineage;
use super::{record::decode, CredentialIssuance, COLLECTION, CREDENTIALS, REVOCATIONS};

/// The application's check for a retirement receipt of one issuance.
pub type ReceiptCheck = fn(&Document, &CredentialIssuance) -> bool;

/// Tell whether a Sandbox still has a credential obligation.
// formal: core — Check the keys of the Sandbox, its marker, its issuance and its stored rows in this order. | credential_issuance::purge_rules::credential_purge_issuance_owed
pub async fn required(
    database: &Database,
    aggregate: &Document,
    sandbox: &Sandbox,
    session: &mut ClientSession,
    receipt: ReceiptCheck,
) -> Result<bool, mongodb::error::Error> {
    let credential = &sandbox.credential;
    if credential_purge_keys_owed(
        credential.current.is_some(),
        credential.pending.is_some(),
        credential.revoke_debt.len(),
    ) {
        return Ok(true);
    }
    let marker = issuance_marker(aggregate.get("credential_issuance_fence"));
    let Some(marked) = credential_purge_marked(marker) else {
        return Ok(true);
    };
    let row = database
        .collection::<Document>(COLLECTION)
        .find_one(doc! {"_id":sandbox.id.as_str()})
        .session(&mut *session)
        .await?;
    if credential_purge_issuance_owed(marked, purge_issuance(row, sandbox, receipt)) {
        return Ok(true);
    }
    let credential = stored_row(database, CREDENTIALS, sandbox, session).await?;
    let revocation = !credential && stored_row(database, REVOCATIONS, sandbox, session).await?;
    Ok(credential_purge_rows_owed(credential, revocation))
}

/// Name the stored type of the issuance marker.
// formal: blocked — Name the stored type of the issuance marker and copy its count. | BSON value | The verifier does not see the value; the test stores every relevant type. | credential_purge::only_a_stored_int64_counts_issuances
pub fn issuance_marker(stored: Option<&Bson>) -> IssuanceMarker {
    match stored {
        None => IssuanceMarker::Missing,
        Some(Bson::Int64(count)) => IssuanceMarker::Int64(*count),
        Some(_) => IssuanceMarker::Other,
    }
}

/// Describe the stored issuance for the purge of one Sandbox.
// formal: core — Decode the issuance and compare its Sandbox and owner. An unreadable one stays an obligation. | credential_issuance::rules::legacy_issuance_same_lineage
pub fn purge_issuance(
    row: Option<Document>,
    sandbox: &Sandbox,
    receipt: ReceiptCheck,
) -> PurgeIssuance {
    let Some(row) = row else {
        return PurgeIssuance::Missing;
    };
    let Ok(intent) = decode(row.clone()) else {
        return PurgeIssuance::Unreadable;
    };
    PurgeIssuance::Stored {
        own: legacy_issuance_same_lineage(
            intent.sandbox_id.as_str(),
            intent.owner.as_str(),
            sandbox.id.as_str(),
            sandbox.owner.as_str(),
        ),
        managed: sandbox.credential.source.is_managed(),
        state: intent.state,
        receipt: receipt(&row, &intent),
    }
}

// formal: blocked — Look for one row of the Sandbox in this collection. | Awaited MongoDB driver | The server finds the row; purge_rules::credential_purge_rows_owed decides on its presence. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::credential_purge_tests::matrix_tests::accepted_issuance_is_not_revocation_finality_for_known_obligations
async fn stored_row(
    database: &Database,
    collection: &str,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<bool, mongodb::error::Error> {
    Ok(database
        .collection::<Document>(collection)
        .find_one(doc! {"sandbox_id":sandbox.id.as_str()})
        .projection(doc! {"_id":1})
        .session(session)
        .await?
        .is_some())
}
