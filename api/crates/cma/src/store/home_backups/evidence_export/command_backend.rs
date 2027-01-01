use super::{observe, Identity, Limits, Result};
use cma_ops::catalog_export_command::{self, CatalogExportBackend};
use mongodb::{options::ClientOptions, Client, Database};
#[cfg(test)]
use std::path::Path;

pub(crate) use catalog_export_command::is_command;

// formal: no decision — Invoke the catalog command with the application snapshot and private-file port.
pub(crate) async fn command(arguments: &[String]) -> Result<String> {
    catalog_export_command::command(&Backend, arguments).await
}

#[cfg(test)]
pub(in crate::store::home_backups) fn publish(path: &Path, bytes: &[u8]) -> Result<String> {
    catalog_export_command::publish(&Backend, path, bytes)
}

struct Backend;

#[async_trait::async_trait]
impl CatalogExportBackend for Backend {
    // formal: no decision — Bind the original application transaction barrier.
    fn bind_client(&self, options: &mut ClientOptions, database: &str) {
        crate::store::transaction_barrier::bind(options, database);
    }

    // formal: no decision — Invoke the original ledger private parent check with the supplied path.
    fn require_private_parent(&self, path: &std::path::Path) -> Result<()> {
        crate::store::ledger_census::files::require_parent(path)
    }

    // formal: no decision — Invoke the original ledger private publication with these exact bytes.
    fn publish_private(&self, path: &std::path::Path, bytes: &[u8]) -> Result<()> {
        crate::store::ledger_census::files::publish(path, bytes)
    }

    // formal: no decision — Read the same snapshot with the supplied identity and original default limits.
    async fn observe(
        &self,
        client: &Client,
        database: &Database,
        source_revision_claim: String,
        executable_sha256: String,
    ) -> Result<Vec<u8>> {
        observe(
            client,
            database,
            Identity {
                source_revision_claim,
                executable_sha256,
            },
            Limits::default(),
            #[cfg(test)]
            &(),
        )
        .await
    }
}
