use super::*;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("summaries_spec.rs");

/// Publication metadata from a verified immutable revision, not the current draft.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedProfileSummary {
    pub revision: u32,
    pub digest: String,
    pub published_at: String,
}

/// One owner-visible profile and its latest publication from the same read snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSummary<T> {
    pub profile: T,
    pub latest_revision: Option<PublishedProfileSummary>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl PublishedProfileSummary {
    #[doc(hidden)]
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_summary_rule(revision, digest, published_at, &result)))]
    pub fn new(revision: u32, digest: &str, published_at: &str) -> Self {
        Self {
            revision,
            digest: digest.to_owned(),
            published_at: published_at.to_owned(),
        }
    }
}

impl From<&AgentProfileRevision> for PublishedProfileSummary {
    // formal: core — Adapt the Agent revision's borrowed String fields to the checked summary constructor. | profiles::store::summaries::PublishedProfileSummary::new
    fn from(value: &AgentProfileRevision) -> Self {
        Self::new(value.revision, &value.digest, &value.published_at)
    }
}

impl From<&WorkspaceProfileRevision> for PublishedProfileSummary {
    // formal: core — Adapt the Workspace revision's borrowed String fields to the checked summary constructor. | profiles::store::summaries::PublishedProfileSummary::new
    fn from(value: &WorkspaceProfileRevision) -> Self {
        Self::new(value.revision, &value.digest, &value.published_at)
    }
}

impl From<&SandboxProfileRevision> for PublishedProfileSummary {
    // formal: core — Adapt the Sandbox revision's borrowed String fields to the checked summary constructor. | profiles::store::summaries::PublishedProfileSummary::new
    fn from(value: &SandboxProfileRevision) -> Self {
        Self::new(value.revision, &value.digest, &value.published_at)
    }
}

macro_rules! memory_summary_page {
    ($method:ident, $profiles:ident, $revisions:ident, $profile:ty) => {
        impl InMemoryProfileStore {
            pub(super) fn $method(
                &self,
                owner: &SubjectId,
                page: &ProfilePageRequest,
            ) -> Result<ProfilePage<ProfileSummary<$profile>>, ProfileStoreError> {
                let state = self.lock();
                let profiles = profile_page(
                    state
                        .$profiles
                        .values()
                        .filter(|profile| !profile.internal && &profile.owner == owner)
                        .map(|profile| (profile.id.to_string(), profile.clone()))
                        .collect(),
                    page,
                )?;
                Ok(ProfilePage {
                    items: profiles
                        .items
                        .into_iter()
                        .map(|profile| {
                            let latest_revision = state
                                .$revisions
                                .iter()
                                .filter(|((id, _), _)| id == &profile.id)
                                .max_by_key(|((_, number), _)| *number)
                                .map(|(_, revision)| PublishedProfileSummary::from(revision));
                            ProfileSummary {
                                profile,
                                latest_revision,
                            }
                        })
                        .collect(),
                    next: profiles.next,
                })
            }
        }
    };
}
memory_summary_page!(agent_summaries, agents, agent_revisions, AgentProfile);
memory_summary_page!(
    workspace_summaries,
    workspaces,
    workspace_revisions,
    WorkspaceProfile
);
memory_summary_page!(
    sandbox_summaries,
    sandboxes,
    sandbox_revisions,
    SandboxProfile
);
