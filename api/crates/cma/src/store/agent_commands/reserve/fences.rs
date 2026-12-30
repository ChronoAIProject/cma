use crate::store::agent_access_requests::grant::read_sandbox_for_access_grant;
use crate::store::sandboxes::read_sandbox;
use cma_core_store::command_reservation_fence::{
    parent_read,
    rules::{
        parent_fence, write_matched, AdmissionCaller, ParentFencePlan, ParentReader, ParentState,
        StoredOwner,
    },
};
use layer2_core::sandbox::agent_io::{AgentCommand, CommandLedgerError, CommandReservation};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::Document;

use super::ApplyError;

pub(super) fn read_reservation_parent(
    parent_row: &Document,
    expected: Option<u64>,
) -> Result<Sandbox, ApplyError> {
    let parent = match parent_read(parent_row, expected) {
        ParentReader::Ordinary => read_sandbox(parent_row),
        ParentReader::AccessGrant => read_sandbox_for_access_grant(parent_row),
        ParentReader::Corrupt => return Err(CommandLedgerError::Corrupt.into()),
        ParentReader::StaleClaim => return Err(CommandLedgerError::StaleClaim.into()),
    };
    parent.map_err(|_| CommandLedgerError::Corrupt.into())
}

pub(super) fn log_fence_refusal(
    condition: &'static str,
    request: &CommandReservation,
    agent_revision: u64,
    sandbox_revision: u64,
    matched: Option<bool>,
    driver_code: Option<i32>,
) {
    tracing::info!(
        agent_hash = %request.admission_agent_hash(),
        condition,
        expected_agent_revision = request.expected_agent_revision,
        observed_agent_revision = agent_revision,
        expected_sandbox_revision = request.parent.expected_revision,
        observed_sandbox_revision = sandbox_revision,
        fence_matched = matched,
        driver_code,
        "Command admission write fence refused"
    );
}

pub(super) fn require_admission_fence(
    result: mongodb::error::Result<mongodb::results::UpdateResult>,
    condition: &'static str,
    request: &CommandReservation,
    agent_revision: u64,
    sandbox_revision: u64,
) -> Result<(), ApplyError> {
    let (matched, driver_code) = match &result {
        Ok(update) if write_matched(update.matched_count) => return Ok(()),
        Ok(_) => (Some(false), None),
        Err(error) => (
            None,
            crate::store::member_write_diagnostics::driver_code(error),
        ),
    };
    log_fence_refusal(
        condition,
        request,
        agent_revision,
        sandbox_revision,
        matched,
        driver_code,
    );
    result?;
    Err(CommandLedgerError::Conflict.into())
}

pub(super) struct ParentFenceContext<'a> {
    pub(super) agent: &'a layer2_core::sandbox::Agent,
    pub(super) parent: &'a Sandbox,
    pub(super) parent_row: &'a Document,
    pub(super) policy_row: Option<&'a Document>,
    pub(super) pending_startup: bool,
    pub(super) sandbox_fence: Option<u64>,
}

pub(super) fn prepare_parent_fence(
    request: &CommandReservation,
    ctx: ParentFenceContext<'_>,
) -> Result<Option<Document>, ApplyError> {
    let state = ParentState {
        startup_pending: ctx.pending_startup,
        is_message: matches!(request.envelope.command, AgentCommand::Message { .. }),
        has_lease_fence: ctx.sandbox_fence.is_some(),
        sandbox_active: ctx.parent.status == layer2_core::sandbox::SandboxStatus::Active,
        operation_in_flight: ctx.parent.in_flight_operation().is_some(),
        followup_pending: ctx.parent.lifecycle.pending_followup_update.is_some(),
        agent_available: matches!(
            ctx.agent.status,
            layer2_core::sandbox::AgentStatus::Ready
                | layer2_core::sandbox::AgentStatus::Working
                | layer2_core::sandbox::AgentStatus::WaitingApproval
        ),
        has_policy: ctx.policy_row.is_some(),
        schema_supported: crate::store::work_schema::require(ctx.parent_row).is_ok(),
        maintenance: ctx
            .parent_row
            .contains_key(crate::store::work_claim_authority::LEDGER_MAINTENANCE_FIELD),
    };
    let caller = request
        .envelope
        .actor
        .ordinary_subject()
        .map(|subject| AdmissionCaller(subject.as_str()));
    match parent_fence(state, caller, StoredOwner(ctx.parent.owner.as_str())) {
        ParentFencePlan::Read => Ok(None),
        ParentFencePlan::Write => {
            let parent_revision =
                crate::store::sandbox_mongo::signed(ctx.parent.revision, "Sandbox revision")
                    .map_err(|_| CommandLedgerError::Corrupt)?;
            let filter = crate::store::work_schema::query(
                crate::store::work_claim_authority::without_ledger_maintenance(
                    mongodb::bson::doc! {
                        "_id": ctx.parent.id.as_str(),
                        "document_schema_version": crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
                        "revision": parent_revision,
                    },
                ),
            );
            Ok(Some(filter))
        }
        ParentFencePlan::RefuseWrite => {
            log_fence_refusal(
                "sandbox_write_fence",
                request,
                ctx.agent.revision,
                ctx.parent.revision,
                Some(false),
                None,
            );
            Err(CommandLedgerError::Conflict.into())
        }
        ParentFencePlan::RefuseRead => {
            tracing::info!(
                agent_hash = %request.admission_agent_hash(),
                condition = "sandbox_read_fence",
                expected_agent_revision = request.expected_agent_revision,
                observed_agent_revision = ctx.agent.revision,
                expected_sandbox_revision = request.parent.expected_revision,
                observed_sandbox_revision = ctx.parent.revision,
                "Command admission sandbox state refused"
            );
            Err(CommandLedgerError::Conflict.into())
        }
    }
}

#[test]
fn ordinary_owner_read_fence_accepts_supported_versions_and_refuses_maintenance() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
    use crate::store::work_claim_authority::LEDGER_MAINTENANCE_FIELD;
    use mongodb::bson::doc;

    let parent = active_sandbox("sbx_owner_read");
    let agent = ready_agent(&parent, "agt_owner_read");
    let request = request(&agent, &parent, "owner-read");
    let fence = |parent_row: &Document| {
        prepare_parent_fence(
            &request,
            ParentFenceContext {
                agent: &agent,
                parent: &parent,
                parent_row,
                policy_row: None,
                pending_startup: false,
                sandbox_fence: None,
            },
        )
    };

    for version in [1_i64, 3, 4, 5, 6, 7] {
        let mut row = doc! {"document_schema_version": version};
        assert!(matches!(fence(&row), Ok(None)), "version {version}");
        row.insert(LEDGER_MAINTENANCE_FIELD, doc! {});
        assert!(matches!(
            fence(&row),
            Err(ApplyError::Domain(CommandLedgerError::Conflict))
        ));
    }
    for version in [2_i64, 8] {
        let row = doc! {"document_schema_version": version};
        assert!(matches!(
            fence(&row),
            Err(ApplyError::Domain(CommandLedgerError::Conflict))
        ));
    }
}

#[cfg(test)]
pub(in crate::store::agent_commands) async fn exercise_retained_sandbox_fences() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
    use layer2_core::sandbox::agent_io::{AgentCommandStore as _, CommandReservationResult};
    use layer2_core::sandbox::store::SandboxStore as _;
    use mongodb::bson::{doc, Bson};

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_retained_fences");
    let agent = ready_agent(&parent, "agt_retained_fences");
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    let sandboxes = doc! {"_id": parent.id.as_str()};

    for (case, lease, expected, refusal) in [
        ("absent", None, 0, None),
        ("null", Some(Bson::Null), 0, None),
        ("int32", Some(doc! {"op_fence": 7_i32}.into()), 7, None),
        ("int64", Some(doc! {"op_fence": 8_i64}.into()), 8, None),
        (
            "stale",
            Some(doc! {"op_fence": 8_i64}.into()),
            7,
            Some(CommandLedgerError::StaleClaim),
        ),
        (
            "zero",
            Some(doc! {"op_fence": 0_i64}.into()),
            0,
            Some(CommandLedgerError::Corrupt),
        ),
        (
            "malformed",
            Some(doc! {"op_fence": "8"}.into()),
            8,
            Some(CommandLedgerError::Corrupt),
        ),
    ] {
        let update = match &lease {
            Some(lease) => doc! {"$set": {"op_lease": lease.clone()}},
            None => doc! {"$unset": {"op_lease": ""}},
        };
        assert_eq!(
            store
                .sandboxes
                .update_one(sandboxes.clone(), update)
                .await
                .unwrap()
                .matched_count,
            1,
        );
        let mut reservation = request(&agent, &parent, case);
        reservation.queue_capacity = 8;
        let command_id = reservation.envelope.command_id.clone();
        let result = store
            .reserve_command_at_sandbox_fence(reservation, expected)
            .await;
        match refusal {
            Some(error) => {
                assert_eq!(result, Err(error), "{case}");
                assert!(
                    store.get_command(&command_id).await.unwrap().is_none(),
                    "{case}"
                );
            }
            None => assert!(
                matches!(result, Ok(CommandReservationResult::Created(_))),
                "{case}: {result:?}"
            ),
        }
        let retained = store
            .sandboxes
            .find_one(sandboxes.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.get("op_lease"), lease.as_ref(), "{case}");
    }
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        4
    );
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn require_approval_origin(
    store: &crate::store::sandbox_mongo::MongoSandboxStore,
    request: &CommandReservation,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    use crate::store::sandbox_credentials::approval::{check_origin, OriginCheck};
    use layer2_core::sandbox::agent_io::{AgentActor, ApprovalOrigin};
    if !matches!(
        request.envelope.command,
        AgentCommand::AnswerApproval { .. }
    ) {
        return Ok(());
    }
    let allowed = match ApprovalOrigin::current() {
        Some(ApprovalOrigin::Person) => true,
        Some(ApprovalOrigin::AgentKey {
            id: Some(key),
            sha256,
        }) => {
            let row = store
                .sandboxes
                .find_one(mongodb::bson::doc! {"_id":request.parent.sandbox_id.as_str()})
                .session(&mut *session)
                .await?
                .ok_or(CommandLedgerError::NotFound)?;
            let parent = read_sandbox(&row).map_err(|_| CommandLedgerError::Corrupt)?;
            check_origin(store, &parent, &key, sha256.as_deref(), session).await?
                == OriginCheck::Allowed
        }
        Some(ApprovalOrigin::AgentKey { id: None, .. }) => false,
        None => matches!(request.envelope.actor, AgentActor::Human { .. }),
    };
    if !allowed {
        return Err(CommandLedgerError::ApprovalRequiresExternalCaller.into());
    }
    Ok(())
}
