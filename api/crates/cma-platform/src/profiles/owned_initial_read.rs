//! Qualify the inline operation's immutable private Agent profile at transfer.
use crate::{
    rules::{
        agent_profile_content_matches, owned_initial_agent_allowed,
        profile_revision_identity_matches, AgentProfileContentView,
    },
    AgentProfileId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

use super::{
    index_plan::{AGENT_PROFILES, AGENT_PROFILE_REVISIONS},
    AgentProfile, AgentProfileContent, AgentProfileRevision, AgentProfileSnapshot,
    ProfileStoreError, SkillRef,
};

#[derive(Debug, thiserror::Error)]
pub enum OwnedInitialAgentError {
    #[error("the prepared Agent Profile does not match its initial publication")]
    Conflict,
    #[error(transparent)]
    Driver(#[from] mongodb::error::Error),
    #[error(transparent)]
    Corrupt(#[from] ProfileStoreError),
}

/// Read the exact initial revision after checking the owned private aggregate.
// formal: blocked — The MongoDB driver and active BSON decoders supply the retained aggregate and initial revision. | rules::owned_initial_agent_allowed, rules::profile_revision_identity_matches, rules::agent_profile_content_matches
pub async fn owned_initial_profile(
    database: &Database,
    owner: &SubjectId,
    id: &AgentProfileId,
    expected: &AgentProfileContent,
    read_aggregate: fn(&Document) -> Result<AgentProfile, ProfileStoreError>,
    read_revision: fn(&Document) -> Result<AgentProfileRevision, ProfileStoreError>,
    session: &mut ClientSession,
) -> Result<AgentProfileSnapshot, OwnedInitialAgentError> {
    let row = database
        .collection::<Document>(AGENT_PROFILES)
        .find_one(doc! {"_id": id.as_str(), "owner": owner.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(OwnedInitialAgentError::Conflict)?;
    let profile = read_aggregate(&row)?;
    if !owned_initial_agent_allowed(
        owner.as_str(),
        profile.owner.as_str(),
        profile.internal,
        profile.visibility.as_str(),
        profile.retired_at.is_some(),
    ) {
        return Err(OwnedInitialAgentError::Conflict);
    }

    let row = database
        .collection::<Document>(AGENT_PROFILE_REVISIONS)
        .find_one(doc! {"profile_id": id.as_str(), "revision": 1_i64})
        .session(session)
        .await?
        .ok_or(OwnedInitialAgentError::Conflict)?;
    let revision = read_revision(&row)?;
    if !profile_revision_identity_matches(
        id.as_str(),
        1,
        revision.profile_id.as_str(),
        revision.revision,
    ) || !content_matches(expected, &revision.content)
    {
        return Err(OwnedInitialAgentError::Conflict);
    }
    Ok(AgentProfileSnapshot::from(&revision))
}

// formal: core — Borrow every content field and every skill field in the stored order. | rules::agent_profile_content_matches
fn content_matches(expected: &AgentProfileContent, observed: &AgentProfileContent) -> bool {
    // formal: no decision — Borrow each skill's source, identifier and version in stored order.
    fn skills(content: &AgentProfileContent) -> Vec<(u8, &str, Option<&str>)> {
        content
            .skills
            .iter()
            .map(
                |SkillRef {
                     source,
                     id,
                     version,
                 }| { (*source as u8, id.as_str(), version.as_deref()) },
            )
            .collect()
    }
    // formal: no decision — Borrow the original scalar content fields and carry the supplied skill view.
    fn view<'a>(
        content: &'a AgentProfileContent,
        skills: &'a [(u8, &'a str, Option<&'a str>)],
    ) -> AgentProfileContentView<'a> {
        let AgentProfileContent {
            isolated_agent,
            model,
            thinking_effort,
            permission_level,
            skills: _,
            system_prompt,
        } = content;
        AgentProfileContentView {
            isolated: *isolated_agent,
            model: model.as_deref(),
            effort: *thinking_effort as u8,
            permission: *permission_level as u8,
            skills,
            prompt: system_prompt,
        }
    }
    let expected_skills = skills(expected);
    let observed_skills = skills(observed);
    agent_profile_content_matches(
        view(expected, &expected_skills),
        view(observed, &observed_skills),
    )
}
