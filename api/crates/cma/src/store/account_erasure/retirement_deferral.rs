//! Discover late managed custody behind the immutable retirement seal.
use super::{guards, Error};
use crate::{
    sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState},
    store::{
        durability::majority_collection,
        outbox_debts::{
            CredentialTarget, OutboxDebtStore, WriterError,
            CREDENTIAL_ISSUANCE_AUTHORITY as AUTHORITY,
        },
        sandbox_credentials::{self, SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS},
        sandbox_mongo::MongoSandboxStore,
        sandbox_transactions::{
            atomic_retire::{retirement_allows_removal, Seal},
            ApplyError,
        },
    },
};
use cma_account::erasure::{
    plan_purge_qualification, plan_retirement_credentials, PurgeQualification,
    RetirementCredentials,
};
use cma_account::retirement_policy::{
    allow_retirement_late_key, bind_retirement_credential_route, late_credential_discovery_allowed,
    late_credential_issuance_allowed, plan_retirement_credential_action, plan_retirement_parent,
    plan_retirement_reference, retirement_provider_key_allowed, retirement_seal_permission,
    RetirementAdmission, RetirementCredentialAction, RetirementCredentialObservation,
    RetirementParent, RetirementReference, RetirementReferenceAction,
};
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Sandbox, SandboxCredentialSource, SandboxStatus},
    CompensationDebtKind,
};
use mongodb::{
    bson::{self, doc, Bson, DateTime, Document},
    ClientSession, Database,
};

mod debt;
pub(in crate::store) mod grace;
use debt::supplemental_key;
pub(in crate::store) use debt::{supplemental_debt_key, SUPPLEMENT};
pub(in crate::store) const SUPPLEMENT_KEYS: &str = "retirement_credential_supplement_keys";

mod late_mint;
pub(in crate::store) use late_mint::schedule_late_mint_revocation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::store) enum Removal {
    Ready,
    Deferred,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PurgeOutcome {
    Purged,
    Deferred,
}

pub(in crate::store) enum PurgeError {
    Conflict,
    Driver(mongodb::error::Error),
}

pub(in crate::store) async fn qualify(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
) -> Result<Removal, ApplyError> {
    use Removal::{Blocked, Deferred, Ready};

    let expected_shard = i64::from(layer2_core::sandbox_shard_id(sandbox.id.as_str()));
    let parent = guards::retirement_lease(row)
        .map_err(|_| invalid("retirement lease"))?
        .map(|lease| {
            let retired = sandbox.status == SandboxStatus::Retired;
            let runtime_retained =
                sandbox.runtime.is_some() || sandbox.lifecycle.suspended_runtime.is_some();
            let home_retained = retired
                && !runtime_retained
                && (sandbox.lifecycle.home.iter().any(|home| !home.released)
                    || sandbox
                        .lifecycle
                        .superseded_homes
                        .iter()
                        .any(|home| !home.home.released));
            let archive_holds = retired
                && !runtime_retained
                && !home_retained
                && super::sandbox_claims::archive_holds(row);
            let custody_ready = cma_account::erasure::retirement_custody_ready(
                retired,
                runtime_retained,
                home_retained,
                archive_holds,
            );
            let shard = row
                .get_i64("shard_id")
                .or_else(|_| row.get_i32("shard_id").map(i64::from));
            RetirementParent {
                lease,
                custody_ready,
                shard: shard.ok(),
            }
        });
    let lease = match plan_retirement_parent(parent, expected_shard) {
        RetirementAdmission::Ready => return Ok(Ready),
        RetirementAdmission::Blocked => return Ok(Blocked),
        RetirementAdmission::CheckSeal(lease) => lease,
    };
    let store = MongoSandboxStore::audit_handles(db.client(), db.name());
    let target = crate::sandbox::native_retire::RetireTarget {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    let allowed = retirement_allows_removal(&store, session, &target, None).await?;
    let Some(lease) = retirement_seal_permission(allowed, lease) else {
        return Ok(Blocked);
    };
    let credentials_owed = sandbox_credentials::purge::required(db, row, sandbox, session)
        .await
        .map_err(ApplyError::Driver)?;
    match plan_retirement_credentials(
        credentials_owed,
        row.get_i64("credential_issuance_fence").ok(),
    ) {
        RetirementCredentials::Blocked => return Ok(Blocked),
        RetirementCredentials::ReadLateKey => {
            let observed =
                RetirementCredentialObservation::LateKey(late_key(db, session, sandbox).await?);
            let RetirementCredentialAction::ReadSealThenSchedule(late) =
                plan_retirement_credential_action(observed)
            else {
                return Ok(Blocked);
            };
            let seal = Seal::read(row, &sandbox.id, &sandbox.owner, &lease)?;
            let scheduled = schedule_supplement(db, session, row, sandbox, &seal, late, 0).await?;
            return Ok(
                if plan_retirement_credential_action(
                    RetirementCredentialObservation::ScheduledSupplement(scheduled),
                ) == RetirementCredentialAction::Deferred
                {
                    Deferred
                } else {
                    Blocked
                },
            );
        }
        RetirementCredentials::CheckOtherDebts => {}
    }

    let mut candidates = majority_collection::<Document>(db, OUTBOX_DEBTS)
        .find(doc! {
            "sandbox_id": sandbox.id.as_str(),
            "$or": [{"owner_id": {"$ne": sandbox.owner.as_str()}}, {"status": {"$ne": "settled"}}],
        })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    while let Some(debt) = candidates
        .next(&mut *session)
        .await
        .transpose()
        .map_err(ApplyError::Driver)?
    {
        // The pool retains its settled prepared-claim receipt for adoption replay.
        let prepared_adoption = OutboxDebtStore::prepared_adoption_matches(&debt);
        if plan_retirement_reference::<()>(RetirementReference::Adopted {
            prepared_adoption,
            settled: None,
        }) != RetirementReferenceAction::ReadAdopted
        {
            return Ok(Blocked);
        }
        let settled = match store
            .outbox_debts()
            .reference_settled(session, &debt, None)
            .await
        {
            Ok(settled) => settled,
            Err(WriterError::Mongo(error)) => return Err(ApplyError::Driver(error)),
            Err(_) => false,
        };
        if plan_retirement_reference::<()>(RetirementReference::Adopted {
            prepared_adoption,
            settled: Some(settled),
        }) != RetirementReferenceAction::Cleared
        {
            return Ok(Blocked);
        }
    }
    let keys = match plan_retirement_reference(RetirementReference::Supplemental {
        keys: row.get(SUPPLEMENT_KEYS),
        settled: None,
    }) {
        RetirementReferenceAction::Cleared => return Ok(Ready),
        RetirementReferenceAction::ReadSupplemental(keys) => keys,
        RetirementReferenceAction::Blocked | RetirementReferenceAction::ReadAdopted => {
            return Ok(Blocked)
        }
    };
    let seal = Seal::read(row, &sandbox.id, &sandbox.owner, &lease)?;
    let settled = debt::supplements_are_settled(db, session, &seal, keys).await?;
    Ok(
        if plan_retirement_reference(RetirementReference::Supplemental {
            keys: Some(keys),
            settled: Some(settled),
        }) == RetirementReferenceAction::Cleared
        {
            Ready
        } else {
            Blocked
        },
    )
}

async fn schedule_supplement(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
    seal: &Seal,
    LateKey {
        identity,
        authority,
        target,
    }: LateKey,
    delay_ms: i64,
) -> Result<Option<String>, ApplyError> {
    let receipt = &seal.receipt;
    let original_fence = i64::try_from(receipt.op_fence).map_err(|_| invalid("retirement seal"))?;
    let kind = CompensationDebtKind::CredentialRevoke.as_str();
    let key = supplemental_key(
        sandbox.id.as_str(),
        sandbox.owner.as_str(),
        &receipt.op_id,
        original_fence,
        &identity,
    )?;
    let envelope = doc! {
        "_id": &key, "debt_key": &key, "kind": kind,
        "resource_kind": "sandbox", "resource_id": sandbox.id.as_str(),
        "sandbox_id": sandbox.id.as_str(), "owner_id": sandbox.owner.as_str(),
        "op_id": &receipt.op_id, "op_fence": original_fence,
        "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
        "source_guard": Bson::Null,
        "payload": {"targets": [&target]},
        AUTHORITY: authority,
        SUPPLEMENT: identity,
    };
    let debts = majority_collection::<Document>(db, OUTBOX_DEBTS);
    if debts
        .find_one(doc! {
            "sandbox_id": sandbox.id.as_str(), "owner_id": sandbox.owner.as_str(),
            SUPPLEMENT: {"$exists": false}, "kind": kind,
            "payload.targets": {"$elemMatch": &target},
        })
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .is_some()
    {
        return Ok(None);
    }
    if !fence_parent(db, session, row, sandbox, &key).await? {
        return Ok(None);
    }
    if supplemental_debt_key(&envelope).ok().flatten().as_deref() != Some(key.as_str()) {
        return Err(invalid("supplemental retirement credential key"));
    }
    if let Some(prior) = debts
        .find_one(doc! {"_id": &key})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    {
        if envelope
            .iter()
            .any(|(field, value)| prior.get(field) != Some(value))
        {
            return Err(invalid("supplemental retirement credential debt"));
        }
    } else {
        let now = DateTime::now().timestamp_millis();
        let mut pending = envelope;
        pending.extend(doc! {
            "status": "pending", "created_at_ms": now,
            "next_attempt_at_ms": now.saturating_add(delay_ms),
            "attempts": 0_i64,
        });
        debts
            .insert_one(pending)
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
    }
    Ok(Some(key))
}

async fn fence_parent(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
    key: &str,
) -> Result<bool, ApplyError> {
    let mut filter =
        guards::retirement_sandbox_fence(row, sandbox).map_err(|_| invalid("retirement parent"))?;
    for field in cma_account::erasure::retirement_parent_fields(super::sandbox_claims::FIELD) {
        filter.insert(
            field,
            match cma_account::erasure::retirement_parent_field(row.get(field)) {
                cma_account::erasure::ParentFence::Equals(value) => doc! {"$eq": value},
                cma_account::erasure::ParentFence::Absent => doc! {"$exists": false},
            },
        );
    }
    let changed = majority_collection::<Document>(db, "sandboxes")
        .update_one(filter, doc! {"$addToSet": {SUPPLEMENT_KEYS: key}})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok(cma_account::erasure::retirement_parent_fenced(
        changed.matched_count,
    ))
}

struct LateKey {
    identity: Document,
    authority: Document,
    target: Document,
}

// formal: blocked — MongoDB reads the exact issuance, credential material and revocation rows. cma-account proves material admission, route binding and the foreign-owner exclusion. | retirement_qualification_requires_exact_retained_authority
async fn late_key(
    db: &Database,
    session: &mut ClientSession,
    sandbox: &Sandbox,
) -> Result<Option<LateKey>, ApplyError> {
    if !late_credential_discovery_allowed(
        sandbox.credential.source.is_managed(),
        sandbox.credential.current.is_some(),
        sandbox.credential.pending.is_some(),
        sandbox.credential.revoke_debt.len(),
    ) {
        return Ok(None);
    }
    let issuance = majority_collection::<Document>(db, sandbox_credentials::issuance::COLLECTION)
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let Some(issuance) =
        issuance.and_then(|row| sandbox_credentials::decode_issuance_record(row).ok())
    else {
        return Ok(None);
    };
    if !late_credential_issuance_allowed(
        issuance.state == IssuanceState::Accepted,
        issuance.owner.as_str(),
        sandbox.owner.as_str(),
    ) {
        return Ok(None);
    }
    let generation = i64::try_from(issuance.generation)
        .map_err(|_| invalid("retirement credential generation"))?;
    let Some(material) = majority_collection::<Document>(db, SANDBOX_CREDENTIALS)
        .find_one(doc! {
            "_id": format!("{}:{generation:020}", sandbox.id),
            "sandbox_id": sandbox.id.as_str(), "owner": sandbox.owner.as_str(),
            "generation": generation,
        })
        .projection(doc! {"provider_key_id": 1, "source": 1, "github_route": 1})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(None);
    };
    let source = match material.get("source") {
        None => SandboxCredentialSource::Managed,
        Some(source) => match bson::deserialize_from_bson(source.clone()) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        },
    };
    let Ok(key) = material.get_str("provider_key_id") else {
        return Ok(None);
    };
    let Some(late) = LateKey::new(
        sandbox,
        &issuance,
        key,
        source.is_managed(),
        material.get("github_route"),
        None,
    )?
    else {
        return Ok(None);
    };
    // Old revocation rows omit the material generation. A foreign owner with
    // the same key cannot supply or inherit the new obligation's authority.
    let foreign = majority_collection::<Document>(db, SANDBOX_CREDENTIAL_REVOCATIONS)
        .find_one(
            doc! {"sandbox_id": sandbox.id.as_str(), "provider_key_id": key,
            "owner": {"$ne": sandbox.owner.as_str()}},
        )
        .projection(doc! {"_id": 1})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .is_some();
    Ok(allow_retirement_late_key(late, foreign))
}

impl LateKey {
    // formal: blocked — BSON Serde encodes and decodes the credential target and route. cma-account verifies managed material admission and the captured connection pin. | retirement_qualification_requires_exact_retained_authority
    fn new(
        sandbox: &Sandbox,
        issuance: &CredentialIssuance,
        key: &str,
        material_managed: bool,
        route: Option<&Bson>,
        captured_connection: Option<&str>,
    ) -> Result<Option<Self>, ApplyError> {
        let IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } = &issuance.identity
        else {
            return Ok(None);
        };
        if !retirement_provider_key_allowed(
            material_managed,
            cma_auth::auth::keys::valid_provider_key_id(key),
            key.starts_with("provided-"),
        ) {
            return Ok(None);
        }
        let generation = i64::try_from(issuance.generation)
            .map_err(|_| invalid("retirement credential generation"))?;
        let identity = doc! {
            "provider_identity": provider_identity, "provider_key_id": key, "generation": generation,
        };
        let target = bson::serialize_to_document(&CredentialTarget::Key {
            provider_identity: provider_identity.clone(),
            provider_key_id: key.to_owned(),
        })
        .map_err(|_| invalid("retirement credential target"))?;
        let mut captured = doc! {
            "target": &target,
            "issuance": {"mint_op_id": &issuance.operation_id, "request_digest": request_digest, "generation": generation},
        };
        if let Some(grant) = issuance.owner_authority {
            captured.insert(
                "original_grant",
                bson::serialize_to_bson(&grant)
                    .map_err(|_| invalid("retirement credential grant"))?,
            );
        }
        let connection = captured_connection
            .map(str::to_owned)
            .or_else(|| crate::sandbox::issuance_connection_ref(sandbox, issuance));
        let route = route
            .filter(|route| **route != Bson::Null)
            .map(|route| {
                bson::deserialize_from_bson::<layer3_adapter::GithubCredentialRoute>(route.clone())
                    .map_err(|_| invalid("retirement credential route"))
            })
            .transpose()?
            .map(|route| {
                let valid = route.is_valid();
                (route.service_id, valid)
            });
        let Ok(connection) = bind_retirement_credential_route(connection, route) else {
            return Ok(None);
        };
        if let Some(connection) = connection {
            captured.insert("connection_ref", connection);
        }
        let authority = doc! {
            "owner_id": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(), "targets": [captured],
        };
        Ok(Some(Self {
            identity,
            authority,
            target,
        }))
    }
}

pub(in crate::store) async fn qualify_purge(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
) -> Result<Removal, ApplyError> {
    let sealed = row.contains_key("retirement_seal");
    let mut legacy_credentials_owed = None;
    loop {
        match plan_purge_qualification(sealed, legacy_credentials_owed) {
            PurgeQualification::QualifyRetirement => {
                return qualify(db, session, row, sandbox).await
            }
            PurgeQualification::Blocked => return Ok(Removal::Blocked),
            PurgeQualification::ReadLegacyCredentialCustody => {
                legacy_credentials_owed = Some(
                    sandbox_credentials::purge::required(db, row, sandbox, session)
                        .await
                        .map_err(ApplyError::Driver)?,
                );
            }
        }
    }
}

pub(super) fn erasure_error(error: ApplyError) -> Error {
    match error {
        ApplyError::Driver(error) => error.into(),
        ApplyError::Domain(SandboxStoreError::InvalidTransaction(field)) => {
            Error::InvalidRecord(field)
        }
        ApplyError::Domain(error) => Error::Store(error.to_string()),
    }
}

pub(in crate::store) fn purge_due(sandbox: &Sandbox, now: &str) -> bool {
    let parse_ms = |stamp| {
        DateTime::parse_rfc3339_str(stamp)
            .ok()
            .map(|date| date.timestamp_millis())
    };
    cma_account::erasure::purge_deadline_elapsed(
        sandbox.purge_after.as_deref().and_then(parse_ms),
        parse_ms(now),
    )
}

fn invalid(field: &'static str) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::InvalidTransaction(field))
}

#[cfg(test)]
#[path = "retirement_deferral_tests.rs"]
mod tests;
