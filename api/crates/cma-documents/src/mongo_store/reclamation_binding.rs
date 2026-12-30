//! Bind physical source custody to the exact installed quota inventory.
use super::quota;
use crate::document_artifacts::{valid_digest, DocumentError};
use mongodb::bson::{doc, DateTime, Document};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Binding {
    pub(super) activation: String,
    pub(super) inventory: String,
    pub(super) namespace: String,
    pub(super) bound_at: DateTime,
}
impl Binding {
    // formal: no decision — Borrow the installed binding and convert the BSON datetime to its stored milliseconds.
    pub(super) fn settlement_evidence(&self) -> crate::rules::SettlementBinding<'_> {
        crate::rules::SettlementBinding {
            activation: &self.activation,
            inventory: &self.inventory,
            namespace: &self.namespace,
            bound_at_millis: self.bound_at.timestamp_millis(),
        }
    }
    // formal: blocked — BSON Document::get_str and get_datetime supply the namespace, inventory and bound time. checked_activation checks the typed install record.
    pub(super) fn read(state: &Document, namespace: &str) -> Result<Self, DocumentError> {
        if !quota::ready(state) {
            return Err(DocumentError::Unavailable);
        }
        crate::rules::namespace_gate(
            true,
            false,
            state.get_str("storage_namespace_sha256").ok(),
            Some(namespace),
        )?;
        Ok(Self {
            activation: state
                .get_str("activation_id")
                .map_err(|_| DocumentError::Corrupt)?
                .into(),
            inventory: state
                .get_str("inventory_sha256")
                .map_err(|_| DocumentError::Corrupt)?
                .into(),
            namespace: namespace.into(),
            bound_at: *state
                .get_datetime("storage_namespace_bound_at")
                .map_err(|_| DocumentError::Corrupt)?,
        })
    }
}

impl quota::MongoDocumentQuotaStore {
    /// Operator attestation is explicit and immutable for an installed baseline.
    // formal: blocked — MongoDB update_one runs the namespace CAS and $$NOW date expression. BSON reads and matched_count confirm the persisted namespace and inventory.
    pub async fn bind_storage(
        &self,
        activation: &str,
        inventory: &str,
        namespace: &str,
    ) -> Result<(), DocumentError> {
        if !super::quota_baseline::valid_activation(activation)
            || !valid_digest(inventory)
            || !valid_digest(namespace)
        {
            return Err(DocumentError::Invalid);
        }
        let state = self
            .rows
            .find_one(doc! {"_id":quota::STATE})
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?
            .ok_or(DocumentError::Unavailable)?;
        let crate::rules::NamespaceBinding {
            activation,
            inventory,
            namespace,
        } = crate::rules::bind_activation(
            quota::ready(&state),
            state.get_str("activation_id").ok(),
            state.get_str("inventory_sha256").ok(),
            crate::rules::NamespaceBinding {
                activation,
                inventory,
                namespace,
            },
        )?;
        let result = self.rows.update_one(doc! {"_id":quota::STATE, "phase":"ready", "activation_id":activation, "inventory_sha256":inventory,
            "$or":[{"storage_namespace_sha256":{"$exists":false}},{"storage_namespace_sha256":namespace}]}, vec![doc! {"$set":{"storage_namespace_sha256":namespace, "source_generations":true, "storage_namespace_bound_at":{"$ifNull":["$storage_namespace_bound_at","$$NOW"]}}}]).await.map_err(quota::unavailable)?;
        crate::rules::authority_replaced(result.matched_count)?;
        let bound = self
            .rows
            .find_one(doc! {"_id":quota::STATE})
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?
            .ok_or(DocumentError::Unavailable)?;
        let verified = Binding::read(&bound, namespace)?;

        crate::rules::binding_readback(
            &verified.activation,
            &verified.inventory,
            activation,
            inventory,
            quota::generation_enabled(&bound),
        )
    }

    // formal: blocked — MongoDB Collection::find_one supplies the current activation. BSON Document::contains_key determines if custody is bound before Binding::read.
    pub async fn verify_storage(
        &self,
        namespace: Option<&str>,
        required: bool,
    ) -> Result<(), DocumentError> {
        let state = self
            .rows
            .find_one(doc! {"_id":quota::STATE})
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?;
        let installed = state.as_ref();
        let bound = installed.is_some_and(|row| row.contains_key("storage_namespace_sha256"));
        if crate::rules::verify_binding(required, installed.is_some(), bound)? {
            let state = installed.ok_or(DocumentError::Unavailable)?;
            Binding::read(state, namespace.ok_or(DocumentError::Unavailable)?)?;
        }
        Ok(())
    }
}
