//! One unresolved issuance barrier per Sandbox, retained across generation changes.
use super::issuance_record::decode;
#[cfg(test)]
use super::issuance_record::validate;
use super::*;
#[cfg(test)]
use crate::sandbox::IssuanceObservation;
use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
use layer2_core::sandbox::Sandbox;
#[cfg(test)]
use mongodb::bson::Bson;
use mongodb::bson::Document;
use mongodb::options::ReadConcern;
use mongodb::ClientSession;
#[cfg(test)]
use transactions::{IssuanceBody, IssuanceTxError};

pub(in crate::store) const COLLECTION: &str = "sandbox_credential_issuance";
pub(in crate::store) mod legacy;
pub(super) mod retirement;
#[cfg(test)]
mod transactions;

fn document(intent: &CredentialIssuance) -> Result<Document, CredentialCustodyError> {
    validate(intent)?;
    Ok(
        doc! {"_id":intent.sandbox_id.as_str(),"document_schema_version":1_i64,
        "record":mongodb::bson::serialize_to_bson(intent).map_err(|_| corrupt())?},
    )
}

pub(super) async fn read(
    store: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
) -> Result<Option<CredentialIssuance>, CredentialCustodyError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let intent = store
        .intents
        .find_one(doc! {"_id":sandbox.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .map(decode)
        .transpose()?;
    if intent.is_none()
        && store
            .sandboxes
            .find_one(doc! {
                "_id":sandbox.id.as_str(), "credential_issuance_fence":{"$exists":true}
            })
            .projection(doc! {"_id":1})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .is_some()
    {
        return Err(CredentialCustodyError::Unavailable(
            "credential intent is missing behind a retained issuance marker".into(),
        ));
    }
    Ok(intent)
}

#[cfg(test)]
pub(super) async fn begin(
    store: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    intent: &CredentialIssuance,
) -> Result<bool, CredentialCustodyError> {
    validate(intent)?;
    let lease = sandbox.work.lease.as_ref().ok_or_else(corrupt)?;
    if !matches!(intent.identity, IssuanceIdentity::Prepared { .. })
        || intent.sandbox_id != sandbox.id
        || intent.owner != sandbox.owner
        || intent.generation != sandbox.credential.next_generation().ok_or_else(corrupt)?
        || intent.original_holder != lease.holder
        || intent.original_fence != lease.fence
        || intent.state != IssuanceState::Unknown
    {
        return Err(corrupt());
    }
    struct BeginBody<'a> {
        store: &'a MongoSandboxCredentialStore,
        sandbox: &'a Sandbox,
        intent: &'a CredentialIssuance,
    }
    impl IssuanceBody<bool> for BeginBody<'_> {
        async fn execute(&mut self, session: &mut ClientSession) -> Result<bool, IssuanceTxError> {
            let (store, sandbox, intent) = (self.store, self.sandbox, self.intent);
            let existing = store
                .intents
                .find_one(doc! {"_id":sandbox.id.as_str()})
                .session(&mut *session)
                .await
                .map_err(IssuanceTxError::Driver)?;
            let filter = if let Some(row) = existing {
                let previous = decode(row)?;
                if previous.owner != sandbox.owner
                    || previous.state == IssuanceState::Unknown
                    || previous.generation > sandbox.credential.key_generation
                    || previous.generation >= intent.generation
                {
                    return Ok(false);
                }
                doc! {"_id":sandbox.id.as_str(),"record.operation_id":previous.operation_id,
                "record.state":"accepted"}
            } else {
                let aggregate = store
                    .sandboxes
                    .find_one(doc! {"_id":sandbox.id.as_str()})
                    .projection(doc! {"credential_issuance_fence":1})
                    .session(&mut *session)
                    .await
                    .map_err(IssuanceTxError::Driver)?
                    .ok_or_else(corrupt)?;
                if aggregate.get_i64("credential_issuance_fence").ok() != Some(1) {
                    // The first intent and its retained aggregate marker commit
                    // atomically. Missing custody after that boundary is not proof
                    // of no dispatch and cannot become another POST.
                    return Err(IssuanceTxError::Custody(
                        CredentialCustodyError::Unavailable(
                            "credential intent is missing behind a retained issuance marker".into(),
                        ),
                    ));
                }
                doc! {"_id":sandbox.id.as_str(),"record":{"$exists":false}}
            };
            crate::store::work_schema::floor::retain_rows(
                &store.collection.clone_with_type::<Document>(),
                session,
            )
            .await
            .map_err(IssuanceTxError::Driver)?;
            let result = store
                .intents
                .replace_one(filter, document(intent)?)
                .upsert(true)
                .session(&mut *session)
                .await
                .map_err(IssuanceTxError::Driver)?;
            Ok(result.matched_count == 1 || result.upserted_id.is_some())
        }
    }
    transactions::run(
        store,
        sandbox,
        BeginBody {
            store,
            sandbox,
            intent,
        },
    )
    .await
}

#[cfg(test)]
pub(super) async fn accept(
    store: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    intent: &CredentialIssuance,
    material: &CredentialMaterial,
) -> Result<(), CredentialCustodyError> {
    validate(intent)?;
    let original = sandbox.work.lease.as_ref().ok_or_else(corrupt)?;
    if original.holder != intent.original_holder
        || original.fence != intent.original_fence
        || intent.state != IssuanceState::Unknown
        || !matches!(intent.identity, IssuanceIdentity::Prepared { .. })
        || material.sandbox_id != intent.sandbox_id
        || material.owner != intent.owner
        || material.authority.generation != intent.generation
        || !material.source.is_managed()
        || !material.matches_connection(sandbox)
    {
        return Err(corrupt());
    }
    let material = store.document(material).map_err(custody_store_error)?;
    let intent_bson = mongodb::bson::serialize_to_bson(intent).map_err(|_| corrupt())?;
    let mut accepted = intent.clone();
    accepted.state = IssuanceState::Accepted;
    let accepted_doc = document(&accepted)?;
    struct AcceptBody<'a> {
        store: &'a MongoSandboxCredentialStore,
        intent: &'a CredentialIssuance,
        material: &'a CredentialDocument,
        intent_bson: &'a Bson,
        accepted_doc: &'a Document,
    }
    impl IssuanceBody<()> for AcceptBody<'_> {
        async fn execute(&mut self, session: &mut ClientSession) -> Result<(), IssuanceTxError> {
            let result = self
                .store
                .intents
                .replace_one(
                    doc! {"_id":self.intent.sandbox_id.as_str(), "record":self.intent_bson.clone()},
                    self.accepted_doc.clone(),
                )
                .session(&mut *session)
                .await
                .map_err(IssuanceTxError::Driver)?;
            if result.matched_count != 1 {
                return Err(IssuanceTxError::Custody(corrupt()));
            }
            self.store
                .collection
                .insert_one(self.material)
                .session(&mut *session)
                .await
                .map_err(IssuanceTxError::Driver)?;
            Ok(())
        }
    }
    transactions::run(
        store,
        sandbox,
        AcceptBody {
            store,
            intent,
            material: &material,
            intent_bson: &intent_bson,
            accepted_doc: &accepted_doc,
        },
    )
    .await
}

#[cfg(test)]
pub(super) async fn observe(
    store: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    intent: &CredentialIssuance,
    observation: IssuanceObservation,
) -> Result<(), CredentialCustodyError> {
    let observation = match observation {
        IssuanceObservation::MetadataOnly { matches } => {
            doc! {"kind":"metadata_only","matches":i64::try_from(matches).map_err(|_| corrupt())?}
        }
        IssuanceObservation::Unavailable => doc! {"kind":"unavailable"},
    };
    struct ObserveBody<'a> {
        store: &'a MongoSandboxCredentialStore,
        sandbox: &'a Sandbox,
        intent: &'a CredentialIssuance,
        observation: &'a Document,
    }
    impl IssuanceBody<()> for ObserveBody<'_> {
        async fn execute(&mut self, session: &mut ClientSession) -> Result<(), IssuanceTxError> {
            let result = self.store.intents.update_one(doc! {"_id":self.sandbox.id.as_str(),
                "record.operation_id":&self.intent.operation_id,"record.owner":self.sandbox.owner.as_str(),
                "record.state":"unknown", "record.next_check_at":{"$regex":crate::store::work_claim_authority::CANONICAL_TIME},
                "$expr":{"$and":[{"$eq":[{"$type":"$record.next_check_at"},"string"]},
                    {"$ne":[{"$convert":{"input":"$record.next_check_at","to":"date","onError":Bson::Null}},Bson::Null]},
                    {"$lte":[{"$convert":{"input":"$record.next_check_at","to":"date","onError":Bson::Null}},"$$NOW"]}]}},
                vec![doc! {"$set":{"last_observation":{"$literal":self.observation.clone()},"observed_at":"$$NOW",
                    "record.next_check_at":{"$dateToString":{"format":"%Y-%m-%dT%H:%M:%SZ","timezone":"UTC",
                        "date":{"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":30_i64}}}}}}])
                .session(&mut *session).await.map_err(IssuanceTxError::Driver)?;
            if result.matched_count != 1 {
                // A concurrent reconciler can move the due time while this request
                // observes the provider. That is unresolved custody, not corruption.
                return Err(IssuanceTxError::Custody(
                    CredentialCustodyError::Unavailable(
                        "credential observation is no longer due".into(),
                    ),
                ));
            }
            Ok(())
        }
    }
    transactions::run(
        store,
        sandbox,
        ObserveBody {
            store,
            sandbox,
            intent,
            observation: &observation,
        },
    )
    .await
}

fn corrupt() -> CredentialCustodyError {
    CredentialCustodyError::Corrupt("credential issuance custody refused".into())
}
fn unavailable(_: mongodb::error::Error) -> CredentialCustodyError {
    CredentialCustodyError::Unavailable("credential issuance outcome is unresolved".into())
}
