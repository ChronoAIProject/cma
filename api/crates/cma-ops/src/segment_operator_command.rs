//! Explicit operator entry point for the original Agent log transactions.

use std::time::Duration;

use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use mongodb::{bson::doc, options::ClientOptions, Client, Database};
use serde_json::{json, Value};

use crate::segment_operator_authority;
use crate::segment_operator_authority_rules::{segment_operator_inventory, SegmentRoleCollections};
use crate::segment_operator_execution_rules::{
    segment_operator_deadline, segment_operator_legacy_failure, segment_operator_preflight,
    segment_operator_schema_ready, OperatorAuditAction, OperatorAuditEffect, OperatorEffect,
    OperatorLegacyFailure, OperatorPreflight, OperatorSchema, OperatorSegmentEffect,
};
use crate::segment_operator_parse::SegmentGateStatus;
use crate::segment_operator_parse_rules::{segment_operator_database, SegmentOperation};

pub type Result<T> = std::result::Result<T, &'static str>;

/// Application-owned schema observations, topology check and transactions.
#[async_trait::async_trait]
pub trait SegmentOperatorBackend: Sync {
    type Gate: SegmentGateStatus + Send;

    fn parse(
        &self,
        arguments: &[String],
    ) -> Result<SegmentOperation<Self::Gate, OperatorAuditAction>>;
    fn bind_client(&self, options: &mut ClientOptions, database: &str);
    async fn require_topology(&self, database: &Database) -> Result<()>;
    async fn segments_pending(&self, database: &Database) -> Result<usize>;
    async fn legacy_answer_pending(&self, database: &Database) -> Result<usize>;
    async fn active_proof_pending(&self, database: &Database) -> Result<usize>;
    async fn legacy_answer(
        &self,
        client: &Client,
        database: &Database,
        agent: &str,
        sequence: u64,
    ) -> std::result::Result<&'static str, OperatorLegacyFailure>;
    async fn gate(
        &self,
        client: &Client,
        database: &Database,
        command: Self::Gate,
    ) -> Result<Value>;
    async fn active_proof(&self, client: &Client, database: &Database, agent: &str) -> Result<i64>;
    async fn audit_run_unit(
        &self,
        client: &Client,
        database: &Database,
        agent: &str,
        id: &str,
        cancel: bool,
    ) -> std::result::Result<String, ()>;
    async fn audit_install(
        &self,
        client: &Client,
        database: &Database,
        agent: &str,
        id: &str,
    ) -> std::result::Result<String, ()>;
}

// formal: blocked — Tokio timeout applies segment_operator_deadline to the complete command. | segment_operator_execution_boundary::operator_deadline_and_refusals_keep_retry_guidance
pub async fn command(
    backend: &impl SegmentOperatorBackend,
    arguments: &[String],
    collections: &SegmentRoleCollections<'_>,
    admission: &str,
) -> Result<Value> {
    let deadline = segment_operator_deadline();
    tokio::time::timeout(
        Duration::from_secs(deadline.seconds),
        execute(backend, arguments, collections, admission),
    )
    .await
    .map_err(|_| deadline.refusal)?
}

// formal: blocked — Environment, MongoDB and async ports supply the original preflight observations to segment_operator_database, segment_operator_preflight, segment_operator_inventory, and segment_operator_schema_ready. | segment_operator_execution_boundary::operator_preflight_keeps_role_targets_and_connection_budget
async fn execute<Backend: SegmentOperatorBackend>(
    backend: &Backend,
    arguments: &[String],
    collections: &SegmentRoleCollections<'_>,
    admission: &str,
) -> Result<Value> {
    let operation = backend.parse(arguments)?;
    let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| "database is required")?;
    segment_operator_database(&name)?;
    let access = operation.access();
    let (selection_seconds, connect_seconds, effect) = match segment_operator_preflight(operation) {
        OperatorPreflight::PrintRole(role) => {
            return serde_json::to_value(segment_operator_authority::role(
                &name,
                role,
                collections,
            ))
            .map_err(|_| "role encoding");
        }
        OperatorPreflight::Connect {
            selection_seconds,
            connect_seconds,
            effect,
        } => (selection_seconds, connect_seconds, effect),
    };
    // A linked writer control still requires its migration-owned inventory.
    segment_operator_inventory(
        access,
        collections.inventory,
        collections.writer_gate,
        admission,
    )?;
    let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| "database URI is required")?;
    let mode = MongoAuthorityMode::from_env("CHRONO_MONGODB_AUTHORITY_MODE")?;
    let mut options = ClientOptions::parse(uri)
        .await
        .map_err(|_| "database configuration")?;
    backend.bind_client(&mut options, &name);
    options.server_selection_timeout = Some(Duration::from_secs(selection_seconds));
    options.connect_timeout = Some(Duration::from_secs(connect_seconds));
    let client = Client::with_options(options).map_err(|_| "database configuration")?;
    let database = client.database(&name);
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| "database authority unavailable")?;
    segment_operator_authority::verify(&status, &name, mode, access, collections)?;
    backend.require_topology(&database).await?;
    match effect {
        OperatorEffect::LegacyAnswer {
            agent,
            sequence,
            label,
        } => {
            segment_operator_schema_ready(
                OperatorSchema::LegacyAnswer,
                backend.legacy_answer_pending(&database).await?,
            )?;
            let status = backend
                .legacy_answer(&client, &database, &agent, sequence)
                .await
                .map_err(segment_operator_legacy_failure)?;
            Ok(json!({"operation":label,"status":status}))
        }
        OperatorEffect::Segments(effect) => {
            segment_operator_schema_ready(
                OperatorSchema::Segments,
                backend.segments_pending(&database).await?,
            )?;
            execute_segment(backend, &client, &database, effect).await
        }
    }
}

// formal: blocked — MongoDB and async trait ports execute exactly the selected Gate, proof or audit effect after segment_operator_preflight and segment_operator_schema_ready. | segment_operator_execution_boundary::audit_effect_keeps_action_and_label
async fn execute_segment<Backend: SegmentOperatorBackend>(
    backend: &Backend,
    client: &Client,
    database: &Database,
    effect: OperatorSegmentEffect<Backend::Gate>,
) -> Result<Value> {
    match effect {
        OperatorSegmentEffect::Gate(command) => backend.gate(client, database, command).await,
        OperatorSegmentEffect::ActiveProof { agent, label } => {
            segment_operator_schema_ready(
                OperatorSchema::ActiveProof,
                backend.active_proof_pending(database).await?,
            )?;
            let revision = backend.active_proof(client, database, &agent).await?;
            Ok(json!({"operation":label,"head_revision":revision}))
        }
        OperatorSegmentEffect::Audit { effect, agent, id } => {
            let (result, label) = match effect {
                OperatorAuditEffect::RunUnit { cancel, label } => (
                    backend
                        .audit_run_unit(client, database, &agent, &id, cancel)
                        .await,
                    label,
                ),
                OperatorAuditEffect::Install { label } => (
                    backend.audit_install(client, database, &agent, &id).await,
                    label,
                ),
            };
            let status = result
                .map_err(|_| "audit refused or commit uncertain; resume the original audit ID")?;
            Ok(json!({"operation":label,"status":status}))
        }
    }
}
