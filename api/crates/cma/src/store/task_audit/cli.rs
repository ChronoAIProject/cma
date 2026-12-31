//! Application connection and private-file adapters for the task audit CLI.
use super::{observe, MongoSandboxStore, Result, Selection};
use crate::store::ledger_census::files;
use cma_core_store::task_audit::{write_audit_artifact, AuditArtifactPort, Report};
use mongodb::{options::ClientOptions, Client};
use std::{path::Path, time::Duration};

struct AuditCommand;

impl AuditArtifactPort for AuditCommand {
    fn read(&self, request: &Path) -> Result<Vec<u8>> {
        files::read(request)
    }

    fn require_parent(&self, output: &Path) -> Result<()> {
        files::require_parent(output)
    }

    fn publish(&self, output: &Path, bytes: &[u8]) -> Result<()> {
        files::publish(output, bytes)
    }

    async fn observe(
        &self,
        selection: &Selection,
        server_selection_timeout: Duration,
        connect_timeout: Duration,
    ) -> Result<Report> {
        let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| "database")?;
        let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| "database")?;
        let mode = cma_service_auth::mongodb_authority::MongoAuthorityMode::from_env(
            "CHRONO_MONGODB_AUTHORITY_MODE",
        )?;
        let mut options = ClientOptions::parse(uri).await.map_err(|_| "database")?;
        options.server_selection_timeout = Some(server_selection_timeout);
        options.connect_timeout = Some(connect_timeout);
        let client = Client::with_options(options).map_err(|_| "database")?;
        crate::store::isolation::verify_with_authority(&client.database(&name), mode)
            .await
            .map_err(|_| "database")?;
        observe(&MongoSandboxStore::audit_handles(&client, &name), selection).await
    }
}

pub(crate) async fn command(request: &Path, output: &Path) -> Result<()> {
    let summary = write_audit_artifact(&AuditCommand, request, output).await?;
    println!(
        "task audit saved: accepted={} exceptions={} writes=false",
        summary.accepted, summary.exceptions
    );
    Ok(())
}
