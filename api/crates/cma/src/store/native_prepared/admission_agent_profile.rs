//! Qualify the inline operation's immutable private Agent profile at transfer.
use super::{corrupt, domain, AdmissionError};
use crate::store::sandbox_mongo::{AGENT_PROFILES, AGENT_PROFILE_REVISIONS};
use layer2_core::profiles::{
    private_agent_profile_id, AgentProfileContent, AgentProfileSnapshot, ProfileVisibility,
};
use layer2_core::{sandbox::SandboxStoreError, SubjectId};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

pub(super) async fn owned_initial_profile(
    database: &Database,
    owner: &SubjectId,
    operation_key: &str,
    expected: &AgentProfileContent,
    session: &mut ClientSession,
) -> Result<AgentProfileSnapshot, AdmissionError> {
    let conflict = || domain(SandboxStoreError::Conflict);
    let key = crate::agent_lifecycle::inline_profile_key(operation_key, "agent");
    let id = private_agent_profile_id(owner, &key).map_err(corrupt)?;
    let row = database
        .collection::<Document>(AGENT_PROFILES)
        .find_one(doc! {"_id": id.as_str(), "owner": owner.as_str()})
        .session(&mut *session)
        .await
        .map_err(AdmissionError::Driver)?
        .ok_or_else(conflict)?;
    let profile = crate::store::agent_profiles::read_profile(&row).map_err(corrupt)?;
    if &profile.owner != owner
        || !profile.internal
        || profile.visibility != ProfileVisibility::Private
        || profile.retired_at.is_some()
    {
        return Err(conflict());
    }

    let row = database
        .collection::<Document>(AGENT_PROFILE_REVISIONS)
        .find_one(doc! {"profile_id": id.as_str(), "revision": 1_i64})
        .session(session)
        .await
        .map_err(AdmissionError::Driver)?
        .ok_or_else(conflict)?;
    let revision = crate::store::agent_profiles::read_revision(&row).map_err(corrupt)?;
    if revision.profile_id != id || revision.revision != 1 || &revision.content != expected {
        return Err(conflict());
    }
    Ok(AgentProfileSnapshot::from(&revision))
}
