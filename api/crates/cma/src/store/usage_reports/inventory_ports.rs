//! Bind report inventory to the retained application Sandbox decoder.
use super::{lifecycle::inventory_report_status, unavailable, ReportingStore};
use cma_usage::{
    report_inventory::{self, InventorySandbox, ReportInventorySource},
    report_inventory_rules::InventoryRuntime,
    sandbox_metrics::{ReportQuery, Result, Scope},
    sandbox_usage::SandboxUsage,
};
use layer2_core::sandbox::Sandbox;
use mongodb::{bson::Document, ClientSession};

pub(crate) type Inventory = report_inventory::Inventory<Sandbox>;

struct ApplicationInventory;

impl ReportInventorySource for ApplicationInventory {
    type Sandbox = Sandbox;
    const QUARANTINE_FIELD: &'static str = super::super::sandbox_quarantine::FIELD;

    // formal: blocked — Apply the established MongoDB state codec before the report_inventory_page snapshot. | metrics_inventory_uses_one_snapshot_and_progress_is_lease_fenced
    fn read_state(&self, document: &Document) -> Result<SandboxUsage> {
        super::super::sandbox_usage::read_state(document).map_err(unavailable)
    }

    // formal: blocked — Apply the established MongoDB Sandbox codec before the report_inventory_conflict check. | retained_sandbox_quarantine_preserves_usage_and_healthy_metadata
    fn read_sandbox(&self, document: &Document) -> Result<Self::Sandbox> {
        super::super::sandboxes::read_sandbox(document).map_err(unavailable)
    }

    // formal: no decision — Project the exact decoded Sandbox ID, owner and revision.
    fn sandbox_identity<'a>(&self, sandbox: &'a Self::Sandbox) -> InventorySandbox<'a> {
        InventorySandbox {
            id: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            revision: sandbox.revision,
        }
    }

    // formal: no decision — Project the original runtime and suspended runtime version options from the decoded Sandbox.
    fn sandbox_runtime<'a>(&self, sandbox: &'a Self::Sandbox) -> InventoryRuntime<'a> {
        InventoryRuntime {
            owner: sandbox.owner.as_str(),
            current: sandbox
                .runtime
                .as_ref()
                .map(|runtime| runtime.runtime_version.as_str()),
            suspended: sandbox
                .lifecycle
                .suspended_runtime
                .as_deref()
                .map(|runtime| runtime.runtime_version.as_str()),
        }
    }
}

// formal: blocked — Use the decoded MongoDB Sandbox only when Usage's report_inventory_owner accepts its actual owner. | retained_sandbox_quarantine_preserves_usage_and_healthy_metadata
pub(crate) fn authoritative_sandbox(item: &Inventory) -> Option<&Sandbox> {
    report_inventory::authoritative_sandbox(item, &ApplicationInventory)
}

// formal: blocked — Pass the MongoDB inventory and duration-based live status to Usage's proved report_inventory_filters. | retained_sandbox_quarantine_preserves_usage_and_healthy_metadata
pub(crate) fn matches(item: &Inventory, query: &ReportQuery) -> bool {
    report_inventory::inventory_matches(
        item,
        query,
        inventory_report_status(item),
        &ApplicationInventory,
    )
}

impl ReportingStore {
    // formal: blocked — Retain the original MongoDB snapshot and reporting timer around Usage's report_inventory_page. | metrics_inventory_uses_one_snapshot_and_progress_is_lease_fenced
    pub(crate) async fn inventory(
        &self,
        session: &mut ClientSession,
        scope: &Scope,
        query: &ReportQuery,
        after: Option<&str>,
    ) -> Result<Vec<Inventory>> {
        let _timer = self.time_read("inventory")?;
        self.persistence
            .inventory_snapshot(session, scope, query, after, &ApplicationInventory)
            .await
    }

    // formal: blocked — Use the original MongoDB Sandbox codec for the Usage report_observation_page cursor. | retained_sandbox_quarantine_preserves_usage_and_healthy_metadata
    pub(crate) async fn observation_page(&self, after: Option<&str>) -> Result<Vec<Sandbox>> {
        self.persistence
            .inventory_observations(after, &ApplicationInventory)
            .await
    }

    // formal: blocked — Submit the actual original Sandbox binding to Usage's MongoDB report_inventory_authority lookup. | metrics_inventory_uses_one_snapshot_and_progress_is_lease_fenced
    pub(crate) async fn authority_unchanged(&self, sandbox: &Sandbox) -> Result<bool> {
        self.persistence
            .inventory_authority_unchanged(ApplicationInventory.sandbox_identity(sandbox))
            .await
    }
}
