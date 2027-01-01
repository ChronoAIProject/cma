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
mod debt_rules;
#[cfg(test)]
mod debt_rules_tests;
pub(in crate::store) mod grace;
use debt::supplemental_key;
pub(in crate::store) use debt::{supplemental_debt_key, SUPPLEMENT};
pub(in crate::store) const SUPPLEMENT_KEYS: &str = "retirement_credential_supplement_keys";

mod late_key_rules;
#[cfg(test)]
mod late_key_rules_tests;
mod late_mint;
mod late_mint_rules;
#[cfg(test)]
mod late_mint_rules_tests;
mod managed_key_rules;
#[cfg(test)]
mod managed_key_rules_tests;
mod purge_rules;
#[cfg(test)]
mod purge_rules_tests;
mod qualify_rules;
#[cfg(test)]
mod qualify_rules_tests;
mod rules;
#[cfg(test)]
mod rules_tests;
pub(in crate::store) use late_mint::schedule_late_mint_revocation;

pub(in crate::store) use super::guards::Removal;

pub(crate) use purge_rules::PurgeOutcome;

pub(in crate::store) enum PurgeError {
    Conflict,
    Driver(mongodb::error::Error),
}

pub(super) use rules::RemovalHold;

/// Why the row of this Sandbox stays, or nothing when it may go.
// formal: core — Project each retained Home and preserve archive ordering after the physical hold. | store::account_erasure::retirement_deferral::rules::removal_hold
pub(super) fn removal_hold(row: &Document, sandbox: &Sandbox) -> Option<RemovalHold> {
    let lifecycle = &sandbox.lifecycle;
    let current = lifecycle.home.as_ref().map(|home| home.released);
    let superseded: Vec<_> = lifecycle
        .superseded_homes
        .iter()
        .map(|home| home.home.released)
        .collect();
    let remains = rules::Remains {
        retired: sandbox.status == SandboxStatus::Retired,
        runtime: sandbox.runtime.is_some(),
        suspended_runtime: lifecycle.suspended_runtime.is_some(),
        home: rules::unreleased_home(current.as_slice()),
        superseded_home: rules::unreleased_home(&superseded),
    };
    rules::removal_hold(remains, || super::sandbox_claims::archive_holds(row))
}

// formal: core — Dispatch the checked seal, credentials and debt plan in the original session. | store::account_erasure::retirement_deferral::qualify_rules::credential_qualification
pub(in crate::store) async fn qualify(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
) -> Result<Removal, ApplyError> {
    use guards::{retirement_credential_outcome, RetirementCredentialWork};
    use qualify_rules::{
        AdoptionAction, CredentialQualification, DirectDebtAction, RetainedLease, RetirementScope,
    };
    use Removal::{Blocked, Ready};

    let retained = guards::retirement_lease(row)
        .map_err(|_| invalid("retirement lease"))?
        .map(|lease| RetainedLease {
            lease,
            removal_held: removal_hold(row, sandbox).is_some(),
            shard: row
                .get_i64("shard_id")
                .or_else(|_| row.get_i32("shard_id").map(i64::from))
                .ok(),
        });
    let lease = match qualify_rules::qualification_scope(
        retained,
        i64::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
    ) {
        RetirementScope::Ready => return Ok(Ready),
        RetirementScope::Blocked => return Ok(Blocked),
        RetirementScope::ReadSeal(lease) => lease,
    };
    let store = MongoSandboxStore::audit_handles(db.client(), db.name());
    let target = crate::sandbox::native_retire::RetireTarget {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    let seal_settled = retirement_allows_removal(&store, session, &target, None).await?;
    let fence = row.get_i64("credential_issuance_fence").ok();
    let next = match qualify_rules::credential_qualification(seal_settled, None, fence) {
        CredentialQualification::ReadCredentials => {
            let required = sandbox_credentials::purge::required(db, row, sandbox, session)
                .await
                .map_err(ApplyError::Driver)?;
            qualify_rules::credential_qualification(seal_settled, Some(required), fence)
        }
        next => next,
    };
    match next {
        CredentialQualification::Blocked | CredentialQualification::ReadCredentials => {
            return Ok(Blocked)
        }
        CredentialQualification::ReadDebts => {}
        CredentialQualification::ReadLateKey => {
            let scheduled = match late_key(db, session, sandbox).await? {
                Some(late) => {
                    let seal = Seal::read(row, &sandbox.id, &sandbox.owner, &lease)?;
                    schedule_supplement(db, session, row, sandbox, &seal, late, 0).await?
                }
                None => None,
            };
            return Ok(retirement_credential_outcome(
                RetirementCredentialWork::LateKey {
                    scheduled: scheduled.is_some(),
                },
            ));
        }
    }

    // Query the whole Sandbox scope. Scalar MongoDB comparisons can also match array elements.
    let mut candidates = majority_collection::<Document>(db, OUTBOX_DEBTS)
        .find(doc! {"sandbox_id": sandbox.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    while let Some(debt) = candidates
        .next(&mut *session)
        .await
        .transpose()
        .map_err(ApplyError::Driver)?
    {
        match qualify_rules::direct_debt_action(
            debt.get_str("sandbox_id").ok(),
            debt.get_str("owner_id").ok(),
            debt.get_str("status").ok(),
            sandbox.id.as_str(),
            sandbox.owner.as_str(),
        ) {
            DirectDebtAction::NextDebt => continue,
            DirectDebtAction::Blocked => return Ok(Blocked),
            DirectDebtAction::ReadAdoption => {}
        }
        // The pool retains its settled prepared-claim receipt for adoption replay.
        let prepared = OutboxDebtStore::prepared_adoption_matches(&debt);
        let next = match qualify_rules::retirement_adoption_action(prepared, None) {
            AdoptionAction::ReadReceipt => {
                let receipt = match store
                    .outbox_debts()
                    .reference_settled(session, &debt, None)
                    .await
                {
                    Ok(settled) => Ok(settled),
                    Err(WriterError::Mongo(error)) => Err(error),
                    Err(_) => Ok(false),
                };
                qualify_rules::retirement_adoption_action(prepared, Some(receipt))
            }
            next => next,
        };
        match next {
            AdoptionAction::NextDebt => {}
            AdoptionAction::Driver(error) => return Err(ApplyError::Driver(error)),
            AdoptionAction::Blocked | AdoptionAction::ReadReceipt => return Ok(Blocked),
        }
    }
    let settled = match row.get(SUPPLEMENT_KEYS) {
        Some(keys) => {
            let seal = Seal::read(row, &sandbox.id, &sandbox.owner, &lease)?;
            Some(debt::supplements_are_settled(db, session, &seal, keys).await?)
        }
        None => None,
    };
    Ok(retirement_credential_outcome(
        RetirementCredentialWork::Supplements { settled },
    ))
}

// formal: core — Preserve the parent fence and stable obligation identity, then insert or replay only the checked debt. | MongoDB BSON and transaction | Compare every expected envelope field with the existing row in the same session. | store::account_erasure::retirement_deferral::debt_rules::supplemental_write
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
    let prior = debts
        .find_one(doc! {"_id": &key})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .map(|prior| {
            envelope
                .iter()
                .map(|(field, value)| prior.get(field) == Some(value))
                .collect::<Vec<_>>()
        });
    match debt_rules::supplemental_write(prior.as_deref()) {
        debt_rules::SupplementalWrite::Reuse => {}
        debt_rules::SupplementalWrite::Refuse => {
            return Err(invalid("supplemental retirement credential debt"));
        }
        debt_rules::SupplementalWrite::Insert => {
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
    let custody_fields = [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "purge_after",
        super::sandbox_claims::FIELD,
        "credential_issuance_fence",
    ]
    .map(|field| guards::as_read(field, row.get(field)));
    filter.insert(
        "$and",
        vec![doc! {"$expr": {"$and": custody_fields.to_vec()}}],
    );
    let changed = majority_collection::<Document>(db, "sandboxes")
        .update_one(filter, doc! {"$addToSet": {SUPPLEMENT_KEYS: key}})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok(changed.matched_count == 1)
}

struct LateKey {
    identity: Document,
    authority: Document,
    target: Document,
}

// formal: core — Use checked issuance, scalar material custody and revocation gates before constructing the obligation. | store::account_erasure::retirement_deferral::late_key_rules::managed_material_key
async fn late_key(
    db: &Database,
    session: &mut ClientSession,
    sandbox: &Sandbox,
) -> Result<Option<LateKey>, ApplyError> {
    if !late_key_rules::look_for_late_issuance(
        sandbox.credential.source.is_managed(),
        sandbox.credential.current.is_some(),
        sandbox.credential.pending.is_some(),
        !sandbox.credential.revoke_debt.is_empty(),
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
    if !late_key_rules::late_issuance_matches(
        issuance.state == IssuanceState::Accepted,
        issuance.owner.as_str(),
        sandbox.owner.as_str(),
    ) {
        return Ok(None);
    }
    let generation = i64::try_from(issuance.generation)
        .map_err(|_| invalid("retirement credential generation"))?;
    let Some(material) = majority_collection::<Document>(db, SANDBOX_CREDENTIALS)
        .find_one(
            doc! {"_id": sandbox_credentials::credential_id(&sandbox.id, issuance.generation)},
        )
        .projection(doc! {
            "sandbox_id": 1, "owner": 1, "generation": 1,
            "provider_key_id": 1, "source": 1, "github_route": 1,
        })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(None);
    };
    let source = material.get("source").map(|source| {
        bson::deserialize_from_bson::<SandboxCredentialSource>(source.clone())
            .map(|source| source.is_managed())
            .map_err(|_| ())
    });
    let observed = late_key_rules::LateMaterial {
        sandbox: material.get_str("sandbox_id").ok(),
        owner: material.get_str("owner").ok(),
        generation: material
            .get_i64("generation")
            .or_else(|_| material.get_i32("generation").map(i64::from))
            .ok(),
        source,
        key: material.get_str("provider_key_id").ok(),
    };
    let Some(key) = late_key_rules::managed_material_key(
        observed,
        sandbox.id.as_str(),
        sandbox.owner.as_str(),
        generation,
    ) else {
        return Ok(None);
    };
    let Some(mut late) = LateKey::new(sandbox, &issuance, key, material.get("github_route"), None)?
    else {
        return Ok(None);
    };
    // Old revocation rows omit the material generation. A foreign owner with
    // the same key cannot supply or inherit the new obligation's authority.
    let mut revocations = majority_collection::<Document>(db, SANDBOX_CREDENTIAL_REVOCATIONS)
        .find(doc! {"sandbox_id": sandbox.id.as_str(), "provider_key_id": key})
        .projection(doc! {"sandbox_id": 1, "owner": 1, "provider_key_id": 1})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    while let Some(revocation) = revocations
        .next(&mut *session)
        .await
        .transpose()
        .map_err(ApplyError::Driver)?
    {
        let custody = late_key_rules::RevocationCustody {
            sandbox: revocation.get_str("sandbox_id").ok(),
            owner: revocation.get_str("owner").ok(),
            key: revocation.get_str("provider_key_id").ok(),
        };
        let Some(checked) = late_key_rules::cleared_late_key(
            late,
            custody,
            sandbox.id.as_str(),
            sandbox.owner.as_str(),
            key,
        ) else {
            return Ok(None);
        };
        late = checked;
    }
    Ok(Some(late))
}

impl LateKey {
    // formal: core — Use the admitted provider identity and key, then bind the retained route before projecting the BSON obligation. | store::account_erasure::retirement_deferral::managed_key_rules::managed_revocation_key
    fn new(
        sandbox: &Sandbox,
        issuance: &CredentialIssuance,
        key: &str,
        route: Option<&Bson>,
        captured_connection: Option<&str>,
    ) -> Result<Option<Self>, ApplyError> {
        let prepared = match &issuance.identity {
            IssuanceIdentity::Prepared {
                provider_identity,
                request_digest,
            } => Some((provider_identity.as_str(), request_digest.as_str())),
            IssuanceIdentity::LegacyUnobserved => None,
        };
        let Some((provider_identity, request_digest, key)) =
            managed_key_rules::managed_revocation_key(prepared, key)
        else {
            return Ok(None);
        };
        let generation = i64::try_from(issuance.generation)
            .map_err(|_| invalid("retirement credential generation"))?;
        let identity = doc! {
            "provider_identity": provider_identity, "provider_key_id": key, "generation": generation,
        };
        let target = bson::serialize_to_document(&CredentialTarget::Key {
            provider_identity: provider_identity.to_owned(),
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
            .transpose()?;
        let checked_route = route.as_ref().map(|route| {
            route
                .is_valid()
                .then_some(route.service_id.as_str())
                .ok_or(())
        });
        let late_key_rules::LateKeyConnection::Use(connection) =
            late_key_rules::late_key_connection(connection.as_deref(), checked_route)
        else {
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

// formal: core — Use the checked credential-observation plan and preserve the existing qualification result. | store::account_erasure::retirement_deferral::purge_rules::purge_next
pub(in crate::store) async fn qualify_purge(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
) -> Result<Removal, ApplyError> {
    use purge_rules::{purge_next, PurgeNext};

    let sealed = row.contains_key("retirement_seal");
    let next = match purge_next(sealed, None) {
        PurgeNext::ReadCredentials => {
            let required = sandbox_credentials::purge::required(db, row, sandbox, session)
                .await
                .map_err(ApplyError::Driver)?;
            purge_next(sealed, Some(required))
        }
        next => next,
    };
    match next {
        PurgeNext::Qualify => qualify(db, session, row, sandbox).await,
        PurgeNext::Block | PurgeNext::ReadCredentials => Ok(Removal::Blocked),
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

// formal: core — Compare the actual decoded deadline and current instant at full BSON precision. | store::account_erasure::retirement_deferral::purge_rules::purge_deadline_due
pub(in crate::store) fn purge_due(sandbox: &Sandbox, now: &str) -> bool {
    let deadline = sandbox
        .purge_after
        .as_deref()
        .and_then(|deadline| DateTime::parse_rfc3339_str(deadline).ok())
        .map(DateTime::timestamp_millis);
    let now = DateTime::parse_rfc3339_str(now)
        .ok()
        .map(DateTime::timestamp_millis);
    purge_rules::purge_deadline_due(deadline, now)
}

fn invalid(field: &'static str) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::InvalidTransaction(field))
}

#[cfg(test)]
#[path = "retirement_deferral_tests.rs"]
mod tests;
