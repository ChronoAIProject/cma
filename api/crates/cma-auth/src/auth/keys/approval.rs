//! Check the approving key against the owner’s connections at decision time.
use super::*;
use crate::bot_key_rules::{approval_key_covers, ApprovalKeyLimits};
use layer2_core::{resource_access::ResourceOwner, SubjectId};
use std::collections::BTreeSet;

#[derive(Deserialize)]
pub(super) struct ApprovalKey {
    id: String,
    credential_source: serde_json::Value,
    purpose: String,
    scopes: String,
    is_active: bool,
    state_version: u64,
    expires_at: Option<String>,
    allow_all_services: bool,
    allow_all_nodes: bool,
    allow_auto_connected_services: bool,
    allowed_service_ids: Vec<String>,
    allowed_node_ids: Vec<String>,
}

impl ApprovalKey {
    pub(super) fn current(&self, key: &str) -> bool {
        let unique = |ids: &[String]| ids.iter().collect::<BTreeSet<_>>().len() == ids.len();
        self.id == key
            && self.credential_source == serde_json::json!({"type":"personal"})
            && self.purpose == "general"
            && self.is_active
            && self.state_version > 0
            && self.scopes.split_whitespace().any(|scope| scope == "proxy")
            && self.expires_at.as_ref().is_none_or(|expiry| {
                bson::DateTime::parse_rfc3339_str(expiry)
                    .is_ok_and(|t| t.to_system_time() > SystemTime::now())
            })
            && unique(&self.allowed_service_ids)
            && unique(&self.allowed_node_ids)
    }

    // formal: core — Use the exact addressed grant and the key's observed service and node lists. | bot_key_rules::approval_key_covers | bot_key_rules::approval_service_grant
    pub(super) fn covers(&self, plan: &scope_plan::ScopePlan, id: &str) -> bool {
        let Some(grant) = plan.approval_grant(id) else {
            return false;
        };
        approval_key_covers(
            &ApprovalKeyLimits {
                service_ids: &self.allowed_service_ids,
                node_ids: &self.allowed_node_ids,
                all_services: self.allow_all_services,
                all_nodes: self.allow_all_nodes,
                auto_connected: self.allow_auto_connected_services,
            },
            id,
            &grant,
        )
    }
}

impl KeyIssuer {
    /// Check CMA and the recorded proposal against the validated route plan.
    pub(in crate::auth) async fn approval_scope(
        &self,
        owner: &SubjectId,
        token: &str,
        key: &str,
        services: &[ServiceId],
        cma: &str,
        requested: &[String],
    ) -> Result<(), KeyIssuerError> {
        use super::super::provider_http::{read_json, ProviderReadError};
        let refused = KeyIssuerError::UnexpectedAuthority;
        let rows = self.service_rows(USER_SERVICES_PATH, token).await?;
        let mut selected: Vec<_> = self
            .resolve_service_rows(token, &rows, services)
            .await?
            .into_iter()
            .map(|entry| entry.row.id.clone())
            .collect();
        if selected.len() != services.len() {
            return Err(refused);
        }
        // A person and their organizations can each connect the same service, and
        // the connection used later can change. A proposed service needs all of
        // them. A service the Agent already has gains nothing from this decision.
        let mut proposed = Vec::new();
        for slug in requested {
            // Resolution preserves request order. Aliases collapsed to a single
            // connection are rejected above, so each service has its own entry.
            let position = services.iter().position(|s| s.as_str() == slug);
            proposed.push(selected[position.ok_or(KeyIssuerError::UnexpectedAuthority)?].clone());
            proposed.extend(
                rows.iter()
                    .filter(|row| {
                        row.is_active == Some(true)
                            && (row.id == *slug || row.slug.as_deref() == Some(slug.as_str()))
                    })
                    .map(|row| row.id.clone()),
            );
        }
        for id in &proposed {
            if !selected.contains(id) {
                selected.push(id.clone());
            }
        }
        let person = ResourceOwner::Person {
            subject: owner.clone(),
        };
        let plan = self.scope_plan(token, &selected, &person).await?;
        // The approval proof has already validated the provider key ID.
        let response = self
            .http
            .get(format!("{}{KEYS_PATH}/{key}", self.base_url))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| KeyIssuerError::Unavailable("key authority unavailable".into()))?;
        let detail: ApprovalKey = read_json(response).await.map_err(|error| match error {
            ProviderReadError::Refused(status) => KeyIssuerError::Refused(status),
            _ => KeyIssuerError::Unavailable("key authority unavailable".into()),
        })?;
        if !detail.current(key) {
            return Err(refused);
        }
        if !proposed.iter().all(|id| detail.covers(&plan, id)) {
            return Err(refused);
        }
        // The key already signed in through CMA, so any of its connections will do.
        let connections: Vec<_> = rows
            .iter()
            .filter(|row| {
                row.is_active == Some(true) && row.catalog_service_id.as_deref() == Some(cma)
            })
            .map(|row| row.id.clone())
            .collect();
        if connections.is_empty() {
            return Err(refused);
        }
        let route;
        let cma_plan = if connections.iter().all(|id| selected.contains(id)) {
            &plan
        } else {
            route = self.scope_plan(token, &connections, &person).await?;
            &route
        };
        if !connections.iter().any(|id| detail.covers(cma_plan, id)) {
            return Err(refused);
        }
        Ok(())
    }
}
