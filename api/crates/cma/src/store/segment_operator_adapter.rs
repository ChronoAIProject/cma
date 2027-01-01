//! Bind the explicit Agent log operator to the application's schema and transactions.

use cma_ops::segment_operator_command::{self, Result, SegmentOperatorBackend};
use cma_ops::segment_operator_execution_rules::OperatorLegacyFailure;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{options::ClientOptions, Client, Database};
use serde_json::Value;

#[cfg(test)]
use mongodb::bson::doc;

use super::agent_log_segments::{
    audit, schema,
    writer_control::{self, command as gate},
    writer_gate::GateName,
};

struct GateCommand {
    name: GateName,
    action: writer_control::Action,
}

// Application binding for migration-owned collection names.
mod authority {
    #[cfg(test)]
    use cma_ops::segment_operator_authority;
    #[cfg(test)]
    use cma_ops::segment_operator_authority_rules::segment_operator_inventory;
    #[cfg(test)]
    pub(super) use cma_ops::segment_operator_authority_rules::SegmentAccess as Access;
    use cma_ops::segment_operator_authority_rules::SegmentRoleCollections;
    #[cfg(test)]
    use cma_service_auth::mongodb_authority::MongoAuthorityMode;
    #[cfg(test)]
    use mongodb::bson::Document;

    use super::super::agent_log_segments as segments;
    #[cfg(test)]
    use super::Result;

    pub(super) const COLLECTIONS: SegmentRoleCollections<'static> = SegmentRoleCollections {
        inventory: segments::COLLECTIONS,
        heads: segments::HEADS,
        segments: segments::SEGMENTS,
        audits: segments::AUDITS,
        projections: segments::PROJECTIONS,
        evidence: segments::EVIDENCE,
        deletion_records: super::super::account_deletions::RECORDS,
        legacy_answers: super::super::legacy_answer::COLLECTION,
        active_proofs: segments::active_proof::COLLECTION,
        writer_gate: segments::writer_gate::COLLECTION,
    };

    // formal: no decision — Pass the supplied inventory and migration-owned names to Ops.
    #[cfg(test)]
    pub(super) fn require_inventory_in(access: Access, inventory: &[&str]) -> Result<()> {
        segment_operator_inventory(
            access,
            inventory,
            segments::writer_gate::COLLECTION,
            segments::writer_admission::COLLECTION,
        )
    }

    // formal: no decision — Bind the original migration-owned collection names for role encoding.
    #[cfg(test)]
    pub(super) fn role(database: &str, access: Access) -> Document {
        segment_operator_authority::role(database, access, &COLLECTIONS)
    }

    // formal: no decision — Pass the connection reply and authority mode with the original collection scope.
    #[cfg(test)]
    pub(super) fn verify(
        status: &Document,
        database: &str,
        mode: MongoAuthorityMode,
        access: Access,
    ) -> Result<()> {
        segment_operator_authority::verify(status, database, mode, access, &COLLECTIONS)
    }
}
// Application bindings for the Gate and Audit parsers and their action types.
mod parse {
    use cma_ops::segment_operator_parse::{self, SegmentAuditCommand, SegmentGateStatus};
    use cma_ops::segment_operator_parse_rules::SegmentOperation;

    use super::{gate, writer_control, GateCommand, Result};
    use crate::store::agent_log_segments::audit_command;
    pub(super) use cma_ops::segment_operator_execution_rules::OperatorAuditAction as AuditAction;

    pub(super) type Operation = SegmentOperation<GateCommand, AuditAction>;

    impl SegmentGateStatus for GateCommand {
        // formal: no decision — Observe whether the parsed Gate action carries its original Status tag.
        fn is_status(&self) -> bool {
            matches!(self.action, writer_control::Action::Status)
        }
    }

    // formal: blocked — Core Store's parsed Audit action supplies its original Rust enum tag to the Ops dispatcher. | store::segment_operations::tests::explicit_commands_retain_audit_identity_and_gate_cas
    fn observed_audit_action(action: audit_command::Action) -> AuditAction {
        match action {
            audit_command::Action::RunUnit => AuditAction::RunUnit,
            audit_command::Action::Cancel => AuditAction::Cancel,
            audit_command::Action::Install => AuditAction::Install,
        }
    }

    // formal: no decision — Bind the original Gate and Audit parsers to the Ops argument dispatcher.
    pub(super) fn operation(arguments: &[String]) -> Result<Operation> {
        segment_operator_parse::operation(
            arguments,
            |values| {
                let gate::Command { name, action } = gate::parse(values)?;
                Ok(GateCommand { name, action })
            },
            |values| {
                let command = audit_command::parse(values)?;
                let action = observed_audit_action(command.action);
                Ok(SegmentAuditCommand {
                    action,
                    agent: command.agent_id,
                    id: command.audit_id,
                })
            },
        )
    }
}
#[cfg(test)]
#[path = "segment_operations/tests.rs"]
mod tests;

#[cfg(test)]
use parse::{AuditAction, Operation};

// formal: no decision — Forward the first CLI argument to Ops for operator selection.
pub(crate) fn is_command(arguments: &[String]) -> bool {
    cma_ops::segment_operator_parse_rules::segment_operator_cli_selected(
        arguments.first().map(String::as_str),
    )
}

// formal: no decision — Pass the arguments and original migration inventory to the Ops command.
pub(crate) async fn command(arguments: &[String]) -> Result<Value> {
    segment_operator_command::command(
        &Application,
        arguments,
        &authority::COLLECTIONS,
        super::agent_log_segments::writer_admission::COLLECTION,
    )
    .await
}

// formal: blocked — The original MongoDB transaction's SandboxStoreError supplies the typed refusal to the Ops segment_operator_legacy_failure rule. | store::segment_operations::tests::operator_legacy_bridge_preserves_failure_tags
fn observed_legacy_failure(error: SandboxStoreError) -> OperatorLegacyFailure {
    match error {
        SandboxStoreError::NotFound => OperatorLegacyFailure::Missing,
        SandboxStoreError::Corrupt(_) => OperatorLegacyFailure::Corrupt,
        SandboxStoreError::SequenceConflict => OperatorLegacyFailure::SequenceConflict,
        _ => OperatorLegacyFailure::Other,
    }
}

struct Application;

#[async_trait::async_trait]
impl SegmentOperatorBackend for Application {
    type Gate = GateCommand;

    // formal: no decision — Forward the original argument slice to the paired owner parsers.
    fn parse(&self, arguments: &[String]) -> Result<parse::Operation> {
        parse::operation(arguments)
    }

    // formal: no decision — Bind the original application transaction barrier to the connected database.
    fn bind_client(&self, options: &mut ClientOptions, database: &str) {
        super::transaction_barrier::bind(options, database);
    }

    // formal: no decision — Forward the connection to the topology owner and retain the operator error text.
    async fn require_topology(&self, database: &Database) -> Result<()> {
        super::sandbox_mongo::require_transaction_topology(database)
            .await
            .map_err(|_| "operator requires a supported replica set or mongos")
    }

    // formal: no decision — Return the original pending count to the Ops admission rule.
    async fn segments_pending(&self, database: &Database) -> Result<usize> {
        schema::pending_count(database)
            .await
            .map_err(|_| "operator schema is unavailable or incompatible")
    }

    // formal: no decision — Return the number of outstanding legacy migration entries.
    async fn legacy_answer_pending(&self, database: &Database) -> Result<usize> {
        super::migrations::legacy_answer_proofs::inspect(database)
            .await
            .map(|pending| pending.len())
    }

    // formal: no decision — Return the number of outstanding active-proof migration entries.
    async fn active_proof_pending(&self, database: &Database) -> Result<usize> {
        super::migrations::agent_log_active_proofs::inspect(database)
            .await
            .map(|pending| pending.len())
    }

    // formal: blocked — MongoDB's legacy proof transaction returns the original identity-bound receipt or SandboxStoreError for observed_legacy_failure before Ops renders the outcome. | store::segment_operations::tests::operator_legacy_bridge_preserves_failure_tags
    async fn legacy_answer(
        &self,
        client: &Client,
        database: &Database,
        agent: &str,
        sequence: u64,
    ) -> std::result::Result<&'static str, OperatorLegacyFailure> {
        super::legacy_answer::advance(client, database, agent, sequence)
            .await
            .map_err(observed_legacy_failure)
    }

    // formal: no decision — Forward the parsed Gate name and action intact and serialize the owner's status.
    async fn gate(
        &self,
        client: &Client,
        database: &Database,
        command: Self::Gate,
    ) -> Result<Value> {
        let status = writer_control::execute(client, database, command.name, command.action)
            .await
            .map_err(|_| "gate refused or commit uncertain; inspect the original revision")?;
        serde_json::to_value(status).map_err(|_| "gate status encoding")
    }

    // formal: no decision — Forward the original Agent to the active proof transaction.
    async fn active_proof(&self, client: &Client, database: &Database, agent: &str) -> Result<i64> {
        super::agent_log_segments::active_proof::prepare(client, database, agent).await
    }

    // formal: no decision — Forward the selected cancellation flag and the original Agent and audit IDs.
    async fn audit_run_unit(
        &self,
        client: &Client,
        database: &Database,
        agent: &str,
        id: &str,
        cancel: bool,
    ) -> std::result::Result<String, ()> {
        audit::run_unit(client, database, agent, id, cancel)
            .await
            .map_err(|_| ())
    }

    // formal: no decision — Forward the original Agent and audit IDs to the install transaction.
    async fn audit_install(
        &self,
        client: &Client,
        database: &Database,
        agent: &str,
        id: &str,
    ) -> std::result::Result<String, ()> {
        audit::install(client, database, agent, id)
            .await
            .map_err(|_| ())
    }
}

#[cfg(test)]
use cma_ops::segment_operator_parse_rules::segment_operator_database as validate_database;
