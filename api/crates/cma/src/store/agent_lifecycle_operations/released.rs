use futures_util::TryStreamExt;
use layer1_public::rest::AgentLifecycleCreateRequest;
use layer2_core::profiles::private_sandbox_profile_id;
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::{
    store::SandboxStoreError, Sandbox, SandboxOrigin, SandboxStatus, SandboxWorkStep,
};
use layer2_core::StoreError;
use layer3_adapter::ReleasedRuntime;
use mongodb::{bson::Document, ClientSession, Database};

use super::{doc, majority_collection, schema, LifecycleBehavior, LifecycleRecord, COLLECTION};
use crate::store::released_runtimes::MongoReleasedRuntimes;

pub(crate) fn managed_lifecycle_release_lane(
    request: &AgentLifecycleCreateRequest,
    behavior: LifecycleBehavior,
) -> Option<ReleasedLane> {
    if request.image.is_some() || request.workspace_id.is_some() || request.sandbox_id.is_some() {
        return None;
    }
    if request.machine_included {
        Some(ReleasedLane::Machine)
    } else {
        (request.desktop
            || matches!(
                behavior,
                LifecycleBehavior::RepositoryChoice | LifecycleBehavior::PublicRepository
            ))
        .then_some(ReleasedLane::Agent)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ReleaseDecision {
    None,
    Authorized(ReleasedLane, String),
    NeedsServedCheck(ReleasedLane, String),
}

fn lifecycle_release_mismatch() -> SandboxStoreError {
    SandboxStoreError::Corrupt("lifecycle release admission differs from its Sandbox".into())
}

fn resolve_pinned_release(
    operation: &LifecycleRecord,
    image: &str,
) -> Result<ReleaseDecision, SandboxStoreError> {
    let lane = managed_lifecycle_release_lane(&operation.input.request, operation.input.behavior)
        .filter(|_| operation.input.resolved_image.as_deref() == Some(image));
    match (operation.released_lane, lane) {
        (Some(recorded), Some(lane))
            if recorded == lane
                && operation.document_schema_version == schema::DOCUMENT_SCHEMA_VERSION =>
        {
            Ok(ReleaseDecision::Authorized(lane, image.to_owned()))
        }
        (Some(_), _) => Err(lifecycle_release_mismatch()),
        // A pre-marker desktop receipt needs proof that its exact image
        // was released in this deployment and lane.
        (None, Some(lane))
            if operation.document_schema_version == schema::DOCUMENT_SCHEMA_VERSION =>
        {
            Ok(ReleaseDecision::NeedsServedCheck(lane, image.to_owned()))
        }
        (None, _) => Ok(ReleaseDecision::None),
    }
}

fn resolve_unpinned_agent_release(
    sandbox: &Sandbox,
    operation: &LifecycleRecord,
    has_lanes: bool,
) -> Result<ReleaseDecision, SandboxStoreError> {
    // Only initial provisioning honors the repository-qualified creation
    // digest; later managed revivals and updates follow the current lane.
    if sandbox.status != SandboxStatus::Provisioning
        || sandbox.work.step != SandboxWorkStep::ProvisionRuntime
        || sandbox.lifecycle.operation.is_some()
        || sandbox.lifecycle.custom_runtime.is_some()
        || sandbox.lifecycle.runtime_image_origin.is_some()
    {
        return Ok(ReleaseDecision::None);
    }
    if operation.owner != sandbox.owner.as_str()
        || (operation.public_repository.is_some() && operation.repository_access_pin.is_some())
    {
        return Err(lifecycle_release_mismatch());
    }
    let request = &operation.input.request;
    let sandbox_key = format!("agent-manager:{}:sandbox", operation.key);
    let expected_profile = private_sandbox_profile_id(&sandbox.owner, &sandbox_key).ok();
    let plain_default_agent = operation.document_schema_version == schema::DOCUMENT_SCHEMA_VERSION
        && operation.input.behavior.uses_repository_profile()
        && request.image.is_none()
        && !request.desktop
        && !request.machine_included
        && request.workspace_id.is_none()
        && request.sandbox_id.is_none()
        && operation
            .sandbox_id
            .as_deref()
            .is_none_or(|id| id == sandbox.id.as_str())
        && expected_profile.as_ref() == Some(&sandbox.profile.id)
        && sandbox.profile.revision == 1;

    match (
        operation.input.resolved_image.as_deref(),
        operation.repository_access_pin.as_ref(),
    ) {
        (Some(resolved), pin) => {
            let lane = managed_lifecycle_release_lane(request, operation.input.behavior);
            if !plain_default_agent || lane != Some(ReleasedLane::Agent) {
                return if operation.released_lane.is_some() {
                    Err(lifecycle_release_mismatch())
                } else {
                    Ok(ReleaseDecision::None)
                };
            }
            if operation
                .released_lane
                .is_some_and(|recorded| recorded != ReleasedLane::Agent)
                || !crate::agent_lifecycle::valid_immutable_image(resolved)
            {
                return Err(lifecycle_release_mismatch());
            }
            if let Some(pin) = pin {
                if pin.owner != sandbox.owner.as_str()
                    || pin.runtime_image != resolved
                    || request
                        .repository
                        .as_ref()
                        .is_none_or(|repo| repo.url != pin.repository)
                {
                    return Err(lifecycle_release_mismatch());
                }
            }
            if operation.released_lane == Some(ReleasedLane::Agent) || !has_lanes {
                Ok(ReleaseDecision::Authorized(
                    ReleasedLane::Agent,
                    resolved.to_owned(),
                ))
            } else {
                Ok(ReleaseDecision::NeedsServedCheck(
                    ReleasedLane::Agent,
                    resolved.to_owned(),
                ))
            }
        }
        (None, Some(pin)) => {
            if operation.released_lane.is_some() {
                return Err(lifecycle_release_mismatch());
            }
            if !plain_default_agent {
                return Ok(ReleaseDecision::None);
            }
            if pin.owner != sandbox.owner.as_str()
                || request
                    .repository
                    .as_ref()
                    .is_none_or(|repo| repo.url != pin.repository)
                || !crate::agent_lifecycle::valid_immutable_image(&pin.runtime_image)
            {
                return Err(lifecycle_release_mismatch());
            }
            if has_lanes {
                Ok(ReleaseDecision::NeedsServedCheck(
                    ReleasedLane::Agent,
                    pin.runtime_image.clone(),
                ))
            } else {
                Ok(ReleaseDecision::Authorized(
                    ReleasedLane::Agent,
                    pin.runtime_image.clone(),
                ))
            }
        }
        (None, None) => {
            if operation.released_lane.is_some() {
                Err(lifecycle_release_mismatch())
            } else {
                Ok(ReleaseDecision::None)
            }
        }
    }
}

pub(in crate::store) async fn admitted_release(
    database: &Database,
    lanes: Option<&MongoReleasedRuntimes>,
    sandbox: &Sandbox,
) -> Result<Option<ReleasedRuntime>, SandboxStoreError> {
    let SandboxOrigin::Lifecycle { operation_id } = &sandbox.origin else {
        return Ok(None);
    };
    let pinned_image = sandbox.profile.content.runtime_image.as_deref();
    if pinned_image.is_some() && lanes.is_none() {
        return Ok(None);
    }
    if pinned_image.is_none()
        && (sandbox.status != SandboxStatus::Provisioning
            || sandbox.work.step != SandboxWorkStep::ProvisionRuntime
            || sandbox.lifecycle.operation.is_some()
            || sandbox.lifecycle.custom_runtime.is_some())
    {
        return Ok(None);
    }
    let operations = majority_collection::<LifecycleRecord>(database, COLLECTION);
    let Some(operation) = operations
        .find_one(doc! { "_id": operation_id, "owner": sandbox.owner.as_str() })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
    else {
        return Ok(None);
    };
    if operation.canary_admission.is_some() || super::canary_key::is_reserved(&operation.key) {
        return Ok(None);
    }
    let decision = match pinned_image {
        Some(image) => resolve_pinned_release(&operation, image)?,
        None => resolve_unpinned_agent_release(sandbox, &operation, lanes.is_some())?,
    };
    let (lane, image) = match decision {
        ReleaseDecision::None => return Ok(None),
        ReleaseDecision::Authorized(lane, image) => (lane, image),
        ReleaseDecision::NeedsServedCheck(lane, image) => {
            let Some(lanes) = lanes else {
                return Ok(None);
            };
            if !lanes.has_served_image(lane, &image).await? {
                return Ok(None);
            }
            (lane, image)
        }
    };
    // The lane fence or repository preflight admitted this exact image.
    // This snapshot supplies its verified metadata for first allocation.
    let (agent, machine) = match lane {
        ReleasedLane::Machine => (String::new(), Some(image)),
        ReleasedLane::Agent => (image, None),
    };
    Ok(Some(ReleasedRuntime {
        revision: 0,
        lane_revisions: None,
        agent,
        machine,
    }))
}

/// Reuse the accepted lifecycle digest before consulting a mutable release.
pub(in crate::store) async fn admitted_creation_release(
    database: &Database,
    sandbox: &Sandbox,
    lease: Option<&str>,
    session: &mut ClientSession,
) -> Result<Option<(ReleasedLane, String)>, SandboxStoreError> {
    let SandboxOrigin::Lifecycle { operation_id } = &sandbox.origin else {
        return Ok(None);
    };
    let Some(lease) = lease else {
        return Ok(None);
    };
    let operation = database
        .collection::<LifecycleRecord>(COLLECTION)
        .find_one(doc! {"_id": operation_id, "owner": sandbox.owner.as_str(), "status": "running", "lease_token": lease})
        .session(session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::Conflict)?;
    let key = format!("agent-manager:{}:sandbox", operation.key);
    if private_sandbox_profile_id(&sandbox.owner, &key)
        .ok()
        .as_ref()
        != Some(&sandbox.profile.id)
        || sandbox.profile.revision != 1
        || operation.sandbox_id.is_some()
    {
        return Err(lifecycle_release_mismatch());
    }
    let decision = match sandbox.profile.content.runtime_image.as_deref() {
        Some(image) => resolve_pinned_release(&operation, image)?,
        None => resolve_unpinned_agent_release(sandbox, &operation, false)?,
    };
    Ok(match decision {
        ReleaseDecision::None => None,
        // A retained resolved-image operation selected this exact digest at
        // acceptance even when it predates the deployment's lane marker.
        ReleaseDecision::Authorized(lane, image)
        | ReleaseDecision::NeedsServedCheck(lane, image) => Some((lane, image)),
    })
}

pub(in crate::store) async fn protects_pool(
    database: &Database,
    machine: bool,
    image: &str,
    capacity: Option<layer3_adapter::SandboxCapacity>,
) -> mongodb::error::Result<bool> {
    // Include old admissions made before the durable lane marker existed.
    let mut filter = doc! {
        "status": { "$in": ["queued", "running", "ready", "waiting_for_connection"] },
        "canary_admission": mongodb::bson::Bson::Null,
        "input.request.image": mongodb::bson::Bson::Null,
        "input.request.workspace_id": mongodb::bson::Bson::Null,
        "input.request.sandbox_id": mongodb::bson::Bson::Null,
    };
    if machine {
        filter.insert("input.resolved_image", image);
        filter.insert("input.request.machine_included", true);
    } else {
        filter.insert("input.request.machine_included", doc! { "$ne": true });
        let branches = if capacity.is_some() {
            // On a same-image Standard retirement, any active managed Standard
            // admission targeting this image—including unpinned default-Agent
            // operations—can select the pool unless its immutable admitted
            // capacity differs.
            vec![
                doc! {"input.resolved_image": image},
                doc! {"repository_access_pin.runtime_image": image},
                doc! {
                    "input.resolved_image": mongodb::bson::Bson::Null,
                    "repository_access_pin": mongodb::bson::Bson::Null,
                },
            ]
        } else {
            vec![
                doc! {"input.resolved_image": image, "input.request.desktop": true},
                doc! {
                    "input.resolved_image": image,
                    "input.behavior": {"$in": ["repository_choice", "public_repository"]},
                },
                doc! {
                    "repository_access_pin.runtime_image": image,
                    "input.behavior": {"$in": ["managed_repository", "repository_choice"]},
                },
            ]
        };
        filter.insert("$or", branches);
    }
    if let Some(capacity) = capacity {
        // The admitted capacity is immutable. A differently sized operation
        // on the same released image cannot select this exact pool.
        // Legacy records without a pin must still defer retirement.
        const MAX_ADMISSIONS: i64 = 10_000;
        let mut rows = majority_collection::<LifecycleRecord>(database, COLLECTION)
            .find(filter)
            .limit(MAX_ADMISSIONS + 1)
            .await?;
        let mut count = 0;
        while let Some(row) = rows.try_next().await? {
            count += 1;
            if count > MAX_ADMISSIONS
                || row
                    .input
                    .capacity
                    .is_none_or(|pin| pin == capacity || pin.cpu_millis == 0 || pin.memory_mib == 0)
            {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    Ok(majority_collection::<Document>(database, COLLECTION)
        .find_one(filter)
        .projection(doc! { "_id": 1 })
        .await?
        .is_some())
}

pub(in crate::store) async fn protects_cold_pool(
    database: &Database,
    spec: &layer3_adapter::agent_sandbox::NativePoolSpec,
) -> Result<bool, StoreError> {
    const LIMIT: i64 = 10_000;
    let filter = doc! {
        "status": {"$nin": ["failed", "succeeded"]},
        "canary_admission": mongodb::bson::Bson::Null,
        "input.request.workspace_id": mongodb::bson::Bson::Null,
        "input.request.sandbox_id": mongodb::bson::Bson::Null,
    };
    let unavailable = |_| StoreError::Unavailable("read cold pool lifecycle admissions".into());
    let mut rows = majority_collection::<LifecycleRecord>(database, COLLECTION)
        .find(filter)
        .limit(LIMIT + 1)
        .await
        .map_err(unavailable)?;
    let mut count = 0;
    while let Some(row) = rows.try_next().await.map_err(unavailable)? {
        count += 1;
        if count > LIMIT {
            return Err(StoreError::Unavailable(
                "cold pool admissions exceed their bound".into(),
            ));
        }
        if spec.cold_canary {
            continue;
        }
        let image = row
            .repository_access_pin
            .as_ref()
            .map(|pin| pin.runtime_image.as_str())
            .or(row.input.resolved_image.as_deref());
        let capacity = row.input.capacity;
        if image.is_none_or(|uri| {
            uri == spec.image.uri
                || super::canary_admission::image_digest(uri)
                    .zip(super::canary_admission::image_digest(&spec.image.uri))
                    .is_some_and(|(left, right)| left == right)
        }) && capacity.is_none_or(|pin| {
            pin.cpu_millis == 0
                || pin.memory_mib == 0
                || (pin.cpu_millis == spec.cpu_millis && pin.memory_mib == spec.memory_mib)
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "released_tests.rs"]
mod tests;
