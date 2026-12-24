//! Definitions that move to `cma-platform`.

use super::*;

pub(super) async fn sandbox_pin(
    db: &Database,
    id: &str,
    revision: u32,
    digest: Option<&str>,
    session: &mut ClientSession,
) -> mongodb::error::Result<Decision> {
    let Some(row) = exact(db, "sandbox_profile_revisions", id, revision, session).await? else {
        return Ok(Decision::Refused);
    };
    let Ok(pin) = sandbox_profiles::read_revision(&row) else {
        return Ok(Decision::Refused);
    };
    if digest.is_some_and(|expected| expected != pin.digest) {
        return Ok(Decision::Refused);
    }
    let mut decision = aggregate(db, "sandbox_profiles", id, session).await?;
    for child in &pin.content.workspace_profiles {
        decision = decision
            .and(workspace_pin(db, child.id.as_str(), child.revision, None, session).await?);
    }
    Ok(decision)
}

pub(super) async fn workspace_pin(
    db: &Database,
    id: &str,
    revision: u32,
    digest: Option<&str>,
    session: &mut ClientSession,
) -> mongodb::error::Result<Decision> {
    let Some(row) = exact(db, "workspace_profile_revisions", id, revision, session).await? else {
        return Ok(Decision::Refused);
    };
    let Ok(pin) = workspace_profiles::read_revision(&row) else {
        return Ok(Decision::Refused);
    };
    if digest.is_some_and(|expected| expected != pin.digest) {
        return Ok(Decision::Refused);
    }
    let mut decision = aggregate(db, "workspace_profiles", id, session).await?;
    for child in &pin.content.agent_profiles {
        decision =
            decision.and(agent_pin(db, child.id.as_str(), child.revision, None, session).await?);
    }
    Ok(decision)
}

pub(super) async fn agent_pin(
    db: &Database,
    id: &str,
    revision: u32,
    digest: Option<&str>,
    session: &mut ClientSession,
) -> mongodb::error::Result<Decision> {
    let Some(row) = exact(db, "agent_profile_revisions", id, revision, session).await? else {
        return Ok(Decision::Refused);
    };
    let Ok(pin) = agent_profiles::read_revision(&row) else {
        return Ok(Decision::Refused);
    };
    if digest.is_some_and(|expected| expected != pin.digest) {
        return Ok(Decision::Refused);
    }
    aggregate(db, "agent_profiles", id, session).await
}

pub(super) async fn aggregate(
    db: &Database,
    collection: &str,
    id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<Decision> {
    let Some(row) = majority_collection::<Document>(db, collection)
        .find_one(doc! {"_id":id,"document_schema_version":DOCUMENT_SCHEMA_VERSION})
        .session(session)
        .await?
    else {
        return Ok(Decision::Refused);
    };
    let fenced = match row.get("account_erasure_fenced") {
        None | Some(Bson::Boolean(false)) => false,
        Some(Bson::Boolean(true)) if row.get_datetime("account_erasure_fenced_at").is_ok() => true,
        _ => return Ok(Decision::Refused),
    };
    let valid = match collection {
        "sandbox_profiles" => sandbox_profiles::read_profile(&row).is_ok(),
        "workspace_profiles" => workspace_profiles::read_profile(&row).is_ok(),
        "agent_profiles" => agent_profiles::read_profile(&row).is_ok(),
        _ => false,
    };
    if !valid {
        return Ok(Decision::Refused);
    }
    if !fenced || profile_documents::is_retained_profile(&row).unwrap_or(false) {
        Ok(Decision::Allowed)
    } else {
        // A pending fenced source cannot create a pin after graph discovery.
        // The unchanged worker retry path resumes after canonical retention.
        Ok(Decision::Pending)
    }
}
