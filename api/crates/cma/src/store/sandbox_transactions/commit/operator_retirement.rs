use super::*;
use crate::sandbox::native_retire::RetireRequest;
use crate::store::native_retirement_action::advance_past_migrated_debt;
use crate::store::outbox_debts::{DebtResource, GuardRef, Origin, WriterError};
use crate::store::sandbox_transactions::sandbox_save::operation_phase::{
    guarded_error, unavailable, value,
};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::operator_retirement_operation_id;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{Bson, DateTime, Document};
use mongodb::ClientSession;

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn predecessor_release(
    row: &Document,
    current: &Sandbox,
    lease: &ActiveOpLease,
    now_ms: i64,
) -> Result<Option<Document>, ApplyError> {
    if current.lifecycle.runtime_provision.is_some() {
        return Err(conflict());
    }
    let origin = crate::store::native_retirement_action::slot_release_origin(
        row,
        &RetirementReceipt {
            sandbox_id: current.id.clone(),
            owner: current.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            accepted_at_ms: now_ms,
        },
    )?;
    Ok(row
        .get_bool("owner_slot_released")
        .unwrap_or(false)
        .then_some(origin))
}

async fn require_clear_create_effects(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    row: &Document,
    current: &Sandbox,
) -> Result<(), ApplyError> {
    use layer2_core::CompensationDebtKind::CredentialRevoke;

    let Some(create) = current.operation_lease().filter(|lease| {
        matches!(
            lease.op_kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        )
    }) else {
        return Ok(());
    };
    let in_flight = current.in_flight_operation().is_some();
    if in_flight
        && ["op_create_allocation_dispatch", "op_create_home_dispatch"]
            .iter()
            .any(|field| row.get(*field).is_some_and(|value| *value != Bson::Null))
    {
        return Err(conflict());
    }
    let origin = Origin {
        resource: DebtResource::Sandbox(current.id.clone()),
        sandbox_id: current.id.clone(),
        owner_id: current.owner.clone(),
        op_id: create.op_id.clone(),
        op_fence: create.originating_fence(),
        write_fence: create.op_fence,
    };
    let guard = GuardRef {
        debt_key: origin.debt_key(CredentialRevoke),
        mint_key: origin.key_tree().credential_issuance_key(),
        origin,
    };
    let dispatch_marker = row.get("mint_dispatch_guard_key");
    let stored = match store.outbox_debts().read_guard(session, &guard).await {
        Ok(stored) => stored,
        Err(WriterError::Missing)
            if dispatch_marker.is_none()
                && !(in_flight && current.credential.source.is_managed()) =>
        {
            return Ok(());
        }
        Err(WriterError::Mongo(error)) => return Err(ApplyError::Driver(error)),
        Err(_) => return Err(conflict()),
    };
    // Mint reservation writes both documents in the same transaction and
    // contends with the guarded parent write below.
    let prepared = stored.contains_key("prepared");
    let matching_dispatch = match dispatch_marker {
        None => !prepared,
        Some(Bson::String(key)) => prepared && key == &guard.debt_key,
        Some(_) => false,
    };
    match (matching_dispatch, stored.get_str("status").ok(), prepared) {
        (true, Some("guard_pending"), false) | (true, Some("settled"), _) => Ok(()),
        _ => Err(conflict()),
    }
}

fn predicate_revision(sandbox: &Sandbox) -> Result<i64, ApplyError> {
    signed(sandbox.revision, "Sandbox revision")
        .map_err(|message| ApplyError::Domain(SandboxStoreError::Corrupt(message)))
}

struct Admission {
    sandbox: Sandbox,
    event: SandboxEvent,
    marker: Document,
    release: Option<Document>,
    preemption: Option<Document>,
}

struct Reservation {
    lease: ActiveOpLease,
    previous_fence: Option<u64>,
    previous_lease: Bson,
    preemption: Option<Document>,
}

async fn reserve_retirement(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    row: &Document,
    current: &Sandbox,
    initial: ActiveOpLease,
    now_ms: i64,
) -> Result<Reservation, ApplyError> {
    let predecessor = current.operation_lease();
    if row.contains_key("retirement_preemption") {
        return Err(conflict());
    }
    let request = RetireRequest {
        sandbox_id: &current.id,
        owner: &current.owner,
        op_id: &initial.op_id,
        member: &initial.owner_member,
        now_ms,
    };
    let lease = advance_past_migrated_debt(
        store,
        session,
        &request,
        initial.clone(),
        predecessor.is_some(),
    )
    .await?;
    if lease.op_fence == initial.op_fence {
        return Ok(Reservation {
            lease,
            previous_fence: predecessor.map(|lease| lease.op_fence),
            previous_lease: row.get("op_lease").cloned().unwrap_or(Bson::Null),
            preemption: None,
        });
    }

    // The reservation writer already advanced the parent inside this transaction.
    // Match that exact lease when publishing the final, unoccupied fence.
    let mut last_reserved = initial;
    last_reserved.op_fence = lease.op_fence - 1;
    let previous_lease = value(&last_reserved).map_err(ApplyError::Domain)?;
    let preemption = if let Some(predecessor) = predecessor {
        let reserved = store
            .sandboxes
            .find_one(doc! { "_id": current.id.as_str(), "op_lease": &previous_lease })
            .projection(doc! { "retirement_preemption.reserved_debts": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let debts = reserved
            .get_document("retirement_preemption")
            .and_then(|proof| proof.get_array("reserved_debts"))
            .map_err(|_| conflict())?;
        Some(doc! {
            "predecessor_op_id": &predecessor.op_id,
            "predecessor_write_fence": predicate_fence(predecessor)?,
            "retire_op_id": &lease.op_id,
            "retire_fence": predicate_fence(&lease)?,
            "reserved_debts": debts.clone(),
        })
    } else {
        None
    };
    Ok(Reservation {
        lease,
        previous_fence: Some(last_reserved.op_fence),
        previous_lease,
        preemption,
    })
}

fn predicate_fence(lease: &ActiveOpLease) -> Result<i64, ApplyError> {
    signed(lease.op_fence, "retirement fence")
        .map_err(|message| ApplyError::Domain(SandboxStoreError::Corrupt(message)))
}

async fn stage(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    expected: &Sandbox,
    requested_at: &str,
    member: &str,
) -> Result<Admission, ApplyError> {
    let identity = doc! {
        "_id": expected.id.as_str(),
        "owner": expected.owner.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    };
    let row = store
        .sandboxes
        .find_one(crate::store::work_schema::query(identity.clone()))
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
    if current != *expected {
        return Err(conflict());
    }

    let now_ms = store
        .sandbox_phases(current.status.as_str())
        .server_time_ms()
        .await
        .map_err(ApplyError::Domain)?;
    let lease = ActiveOpLease::successor(
        current.operation_lease(),
        operator_retirement_operation_id(&current),
        MajorOpKind::RetireSandbox,
        member.to_owned(),
        now_ms,
    )
    .ok_or_else(conflict)?;
    let release = predecessor_release(&row, &current, &lease, now_ms)?;
    require_clear_create_effects(store, session, &row, &current).await?;
    let mut next = current.clone();
    next.begin_retirement(requested_at.to_owned(), lease.clone())
        .map_err(|_| conflict())?;
    crate::store::native_retirement_action::preserve_custody(&row, &current, &next)
        .map_err(ApplyError::Domain)?;
    let Reservation {
        lease,
        previous_fence,
        previous_lease,
        preemption,
    } = reserve_retirement(store, session, &row, &current, lease, now_ms).await?;
    next.hydrate_operation_lease(Some(lease.clone()));
    next.validate().map_err(|_| conflict())?;

    let mut predicate = identity;
    predicate.insert("revision", predicate_revision(&current)?);
    predicate.insert("op_lease", previous_lease);
    predicate.insert("channel_reuse_cleanup_execution", doc! { "$exists": false });
    predicate.insert(
        "$expr",
        doc! { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
    );
    let predicate = crate::store::work_publication::sandbox(predicate, current.id.as_str())
        .map_err(ApplyError::Domain)?;
    let filter = lifecycle_admission_filter(
        current.id.as_str(),
        previous_fence,
        current.status.as_str(),
        predicate,
    )
    .map_err(guarded_error)
    .map_err(ApplyError::Domain)?;
    let mut fields = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
    fields.insert("op_lease", value(&lease).map_err(ApplyError::Domain)?);
    if let Some(release) = &release {
        fields.insert("owner_slot_release_origin", release.clone());
    }
    fields.insert(
        "shard_id",
        i32::from(layer2_core::sandbox_shard_id(next.id.as_str())),
    );
    fields.insert("op_attempt", 0_i64);
    let marker = doc! {
        "op_id": &lease.op_id,
        "op_fence": predicate_fence(&lease)?,
        "predecessor": {
            "status": current.status.as_str(),
            "revision": predicate_revision(&current)?,
            "op_lease": row.get("op_lease").cloned().unwrap_or(Bson::Null),
        },
    };
    fields.insert("operator_retirement_admission", marker.clone());
    if let Some(preemption) = &preemption {
        fields.insert("retirement_preemption", preemption.clone());
    }
    let mut update = crate::store::work_lease_update::replacement(fields);
    update.push(doc! { "$unset": [
        "pending_followup_update", "op_retry_at_ms", "op_rollback_cause",
        "op_committed_phase", "op_terminal_result",
    ] });
    let result = store
        .sandboxes
        .update_one(crate::store::work_schema::query(filter), update)
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if result.matched_count != 1 {
        return Err(conflict());
    }
    let event = append_in_transaction(
        store,
        session,
        &next.id,
        requested_at.to_owned(),
        SandboxEventKind::StatusChanged {
            from: current.status,
            to: next.status,
        },
    )
    .await?;
    Ok(Admission {
        sandbox: next,
        event,
        marker,
        release,
        preemption,
    })
}

pub(super) async fn admit(
    store: &MongoSandboxStore,
    expected: &Sandbox,
    requested_at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    DateTime::parse_rfc3339_str(requested_at)
        .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))?;
    let member = store
        .agent_manager_instance()
        .ok_or(SandboxStoreError::InvalidTransaction(
            "operator retirement has no manager identity",
        ))?;
    let write_store = store.clone();
    let verify_store = store.clone();
    let expected = expected.clone();
    let requested_at = requested_at.to_owned();
    let member = member.to_owned();
    let admission = store
        .retirement_transaction(
            async move |session| {
                stage(&write_store, session, &expected, &requested_at, &member).await
            },
            async move |admission| {
                let sandbox = &admission.sandbox;
                let mut session = verify_store
                    .client
                    .start_session()
                    .snapshot(true)
                    .await
                    .map_err(unavailable)?;
                let row = verify_store
                    .sandboxes
                    .find_one(doc! {
                        "_id": sandbox.id.as_str(),
                        "owner": sandbox.owner.as_str(),
                    })
                    .session(&mut session)
                    .await
                    .map_err(unavailable)?;
                let Some(row) = row else { return Ok(None) };
                if &read_sandbox(&row)? != sandbox
                    || row.get_document("operator_retirement_admission").ok()
                        != Some(&admission.marker)
                    || row.get_document("owner_slot_release_origin").ok()
                        != admission.release.as_ref()
                    || row.get("retirement_preemption").map(Bson::as_document)
                        != admission.preemption.as_ref().map(Some)
                    || reconcile_event_with_snapshot_session(
                        &verify_store,
                        &admission.event,
                        &mut session,
                    )
                    .await?
                    .is_none()
                {
                    return Ok(None);
                }
                Ok(Some(admission))
            },
        )
        .await?;
    store.sandbox_admitted.notify_one();
    Ok(admission.sandbox)
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::SandboxRuntimeProvisionReservation;

    #[test]
    fn a_live_provision_reservation_prevents_replacing_the_incumbent() {
        let mut parent = crate::store::sandbox_mongo_integration_tests::sandbox("sbx-retire-test");
        parent.lifecycle.runtime_provision = Some(SandboxRuntimeProvisionReservation {
            operation_id: "reserved-create".into(),
            generation: 2,
        });
        let retire = ActiveOpLease::successor(
            None,
            "operator-retire".into(),
            MajorOpKind::RetireSandbox,
            "retire-member".into(),
            10_000,
        )
        .unwrap();
        assert!(matches!(
            predecessor_release(&doc! {}, &parent, &retire, 10_000),
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    }
}
