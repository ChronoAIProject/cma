use std::collections::BTreeSet;

use crate::payload::{extract_action, extract_optional_repository_id};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityError {
    Invalid,
    Forbidden,
    Unavailable,
}

impl std::fmt::Display for AuthorityError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Invalid => "invalid GitHub request",
            Self::Forbidden => "GitHub installation authority was refused",
            Self::Unavailable => "GitHub source storage is unavailable",
        })
    }
}

impl std::error::Error for AuthorityError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingScope {
    pub app_id: u64,
    pub account_id: u64,
    pub status: String,
    pub authority_revision: u64,
    pub version: u64,
    pub repository_ids: Vec<u64>,
    pub requested_repository_ids: Vec<u64>,
    pub approved_repository_ids: Vec<u64>,
    pub excluded_repository_ids: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleTransition {
    pub scope: BindingScope,
    pub action: String,
    pub repository_id: Option<u64>,
    pub authority_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryAuthorityDecision {
    Approved,
    Ignored {
        reason: &'static str,
        authority_revision: u64,
    },
    OwnerChanged {
        scope: BindingScope,
        previous_version: u64,
        reason: &'static str,
    },
}

/// Outside-scope repositories already have no authority. Retain exclusions
/// only for the approved/requested scope, never an installation inventory.
pub fn exclude_repository(scope: &mut BindingScope, id: u64) {
    if (scope.approved_repository_ids.contains(&id) || scope.requested_repository_ids.contains(&id))
        && !scope.excluded_repository_ids.contains(&id)
    {
        scope.excluded_repository_ids.push(id);
        scope.excluded_repository_ids.sort_unstable();
    }
    scope.repository_ids.retain(|candidate| *candidate != id);
}

pub fn is_repository_approved(scope: &BindingScope, repository_id: u64) -> bool {
    scope.status == "active"
        && scope.repository_ids.contains(&repository_id)
        && !scope.excluded_repository_ids.contains(&repository_id)
}

pub fn apply_lifecycle_event(
    scope: &BindingScope,
    event: &str,
    payload: &serde_json::Value,
) -> Result<LifecycleTransition, AuthorityError> {
    if !matches!(
        event,
        "installation" | "installation_repositories" | "repository"
    ) {
        return Err(AuthorityError::Invalid);
    }
    let mut updated = scope.clone();
    let mut repository_tightening = false;
    let repository_id = if event == "repository" {
        extract_optional_repository_id(payload)
    } else {
        None
    };

    if event == "repository" {
        if payload.get("issue").is_some()
            || payload.get("pull_request").is_some()
            || payload.get("installation").is_none_or(|installation| {
                installation
                    .get("app_id")
                    .and_then(serde_json::Value::as_u64)
                    .is_some_and(|app_id| app_id != updated.app_id)
            })
            || repository_id.is_none_or(|id| id == 0)
            || payload
                .pointer("/repository/owner/id")
                .and_then(serde_json::Value::as_u64)
                .is_none_or(|id| id == 0)
        {
            return Err(AuthorityError::Invalid);
        }
    } else if payload
        .pointer("/installation/app_id")
        .and_then(serde_json::Value::as_u64)
        != Some(updated.app_id)
        || payload
            .pointer("/installation/account/id")
            .and_then(serde_json::Value::as_u64)
            != Some(updated.account_id)
        || payload.get("issue").is_some()
        || payload.get("pull_request").is_some()
    {
        return Err(AuthorityError::Invalid);
    }

    let action = extract_action(payload).ok_or(AuthorityError::Invalid)?;

    if event == "repository" {
        if !matches!(action, "created" | "renamed" | "transferred" | "deleted") {
            return Err(AuthorityError::Invalid);
        }
        let repo_id = repository_id.ok_or(AuthorityError::Invalid)?;
        let repository_owner = payload
            .pointer("/repository/owner/id")
            .and_then(serde_json::Value::as_u64)
            .ok_or(AuthorityError::Invalid)?;
        if action == "transferred" || action == "deleted" || repository_owner != updated.account_id
        {
            repository_tightening = true;
            exclude_repository(&mut updated, repo_id);
        }
    } else if event == "installation_repositories" {
        if !matches!(action, "added" | "removed")
            || !payload
                .get("repositories_added")
                .is_some_and(serde_json::Value::is_array)
            || !payload
                .get("repositories_removed")
                .is_some_and(serde_json::Value::is_array)
        {
            return Err(AuthorityError::Invalid);
        }
        if action == "removed" {
            let removed = payload
                .get("repositories_removed")
                .and_then(serde_json::Value::as_array)
                .ok_or(AuthorityError::Invalid)?;
            let ids = removed
                .iter()
                .map(|repository| {
                    repository
                        .get("id")
                        .and_then(serde_json::Value::as_u64)
                        .filter(|id| *id > 0)
                        .ok_or(AuthorityError::Invalid)
                })
                .collect::<Result<BTreeSet<_>, _>>()?;
            repository_tightening = !ids.is_empty();
            for id in ids {
                exclude_repository(&mut updated, id);
            }
        }
    } else {
        if !matches!(
            action,
            "created" | "deleted" | "suspend" | "unsuspend" | "new_permissions_accepted"
        ) || payload.get("repositories_added").is_some()
            || payload.get("repositories_removed").is_some()
        {
            return Err(AuthorityError::Invalid);
        }
        updated.status = match action {
            "suspend" if updated.status != "uninstalled" => "suspended",
            "deleted" => "uninstalled",
            _ => &updated.status,
        }
        .into();
    }

    let eligibility_changed = updated.status != scope.status
        || (updated.status == "active" && updated.repository_ids != scope.repository_ids);
    if eligibility_changed {
        updated.authority_revision = updated
            .authority_revision
            .checked_add(1)
            .ok_or(AuthorityError::Unavailable)?;
    }
    if repository_tightening || updated != *scope {
        updated.version = updated
            .version
            .checked_add(1)
            .ok_or(AuthorityError::Unavailable)?;
    }

    let authority_changed = updated.version != scope.version;
    Ok(LifecycleTransition {
        scope: updated,
        action: action.into(),
        repository_id,
        authority_changed,
    })
}

pub fn apply_binding_verification(
    scope: &BindingScope,
    repository_ids: &[u64],
) -> Result<BindingScope, AuthorityError> {
    if scope.status == "uninstalled" {
        return Err(AuthorityError::Forbidden);
    }
    let mut updated = scope.clone();
    let eligibility_changed = updated.status != "active"
        || updated.repository_ids.iter().collect::<BTreeSet<_>>()
            != repository_ids.iter().collect::<BTreeSet<_>>();
    updated.version = updated
        .version
        .checked_add(1)
        .ok_or(AuthorityError::Unavailable)?;
    if eligibility_changed {
        updated.authority_revision = updated
            .authority_revision
            .checked_add(1)
            .ok_or(AuthorityError::Unavailable)?;
    }
    updated.status = "active".into();
    updated.approved_repository_ids = repository_ids.to_vec();
    updated.repository_ids = repository_ids.to_vec();
    updated
        .excluded_repository_ids
        .retain(|id| updated.requested_repository_ids.contains(id) && !repository_ids.contains(id));
    Ok(updated)
}

pub fn classify_delivery_authority(
    scope: &BindingScope,
    repository_id: u64,
    repository_owner_id: u64,
) -> Result<DeliveryAuthorityDecision, AuthorityError> {
    if repository_owner_id != scope.account_id {
        let previous_version = scope.version;
        let eligible = scope.status == "active" && scope.repository_ids.contains(&repository_id);
        let mut updated = scope.clone();
        exclude_repository(&mut updated, repository_id);
        updated.version = updated
            .version
            .checked_add(1)
            .ok_or(AuthorityError::Unavailable)?;
        if eligible {
            updated.authority_revision = updated
                .authority_revision
                .checked_add(1)
                .ok_or(AuthorityError::Unavailable)?;
        }
        return Ok(DeliveryAuthorityDecision::OwnerChanged {
            scope: updated,
            previous_version,
            reason: "repository_owner_changed",
        });
    }
    if scope.status != "active" {
        let reason = match scope.status.as_str() {
            "pending_verification" => "installation_pending_verification",
            "suspended" => "installation_suspended",
            "uninstalled" => "installation_uninstalled",
            _ => return Err(AuthorityError::Unavailable),
        };
        return Ok(DeliveryAuthorityDecision::Ignored {
            reason,
            authority_revision: scope.authority_revision,
        });
    }
    if !is_repository_approved(scope, repository_id) {
        return Ok(DeliveryAuthorityDecision::Ignored {
            reason: "repository_not_approved",
            authority_revision: scope.authority_revision,
        });
    }
    Ok(DeliveryAuthorityDecision::Approved)
}
