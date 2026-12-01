use crate::store::agent_access_requests::grant::read_sandbox_for_access_grant;
use crate::store::sandboxes::read_sandbox;
use layer2_core::sandbox::agent_io::{CommandLedgerError, CommandReservation};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{Bson, Document};

use super::ApplyError;

pub(super) fn read_reservation_parent(
    parent_row: &Document,
    expected: Option<u64>,
) -> Result<Sandbox, ApplyError> {
    let parent = if let Some(expected) = expected {
        let current = match parent_row.get("op_lease") {
            None | Some(Bson::Null) => 0,
            Some(Bson::Document(lease)) => match lease.get("op_fence") {
                Some(Bson::Int32(value)) if *value > 0 => *value as u64,
                Some(Bson::Int64(value)) if *value > 0 => *value as u64,
                _ => return Err(CommandLedgerError::Corrupt.into()),
            },
            _ => return Err(CommandLedgerError::Corrupt.into()),
        };
        if current != expected {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        read_sandbox_for_access_grant(parent_row)
    } else {
        read_sandbox(parent_row)
    };
    parent.map_err(|_| CommandLedgerError::Corrupt.into())
}

pub(super) fn require_admission_fence(
    result: mongodb::error::Result<mongodb::results::UpdateResult>,
    condition: &'static str,
    request: &CommandReservation,
    agent_revision: u64,
    sandbox_revision: u64,
) -> Result<(), ApplyError> {
    let (matched, driver_code) = match &result {
        Ok(update) if update.matched_count == 1 => return Ok(()),
        Ok(_) => (Some(false), None),
        Err(error) => (
            None,
            crate::store::member_write_diagnostics::driver_code(error),
        ),
    };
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
    result?;
    Err(CommandLedgerError::Conflict.into())
}

#[cfg(test)]
pub(in crate::store::agent_commands) async fn exercise_retained_sandbox_fences() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
    use layer2_core::sandbox::agent_io::{AgentCommandStore as _, CommandReservationResult};
    use layer2_core::sandbox::store::SandboxStore as _;
    use mongodb::bson::doc;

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
