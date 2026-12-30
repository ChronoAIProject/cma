//! How a share stands in the Guild workspace it was made with: what the
//! workspace is told of it, and what the workspace can answer. How the
//! workspace is reached is known below this layer.
use super::desk::GuildScreen;
use crate::guild_shares::{GuildShare, GuildShareError, GuildShareId};
use async_trait::async_trait;
use layer2_core::{
    sandbox::{AgentTitleSource, AgentTitleStore, AgentTitleStoreError},
    AgentId, SubjectId,
};
use std::{fmt, sync::Arc, time::Duration};

/// The longest name a workspace shows for a listed Agent, in characters.
pub const MAX_LISTING_NAME_CHARS: usize = 100;
/// What an Agent its owner gave no name is listed as, before the last
/// characters of its share's id.
const UNNAMED: &str = "CMA Agent";
const UNNAMED_ID_CHARS: usize = 6;

/// How a listed share takes work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildAvailability {
    /// Keeps what it has and is offered nothing new.
    Paused,
    /// Is offered work, and takes it.
    Active,
}

impl GuildAvailability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::Active => "active",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Paused, Self::Active]
            .into_iter()
            .find(|availability| availability.as_str() == value)
    }
}

/// What a workspace is told of a share while the share is listed there.
#[derive(Clone, PartialEq, Eq)]
pub struct GuildListing {
    pub share_id: GuildShareId,
    pub guild_workspace_id: String,
    /// The person who shared the Agent, and the only one who may start it.
    pub owner: SubjectId,
    /// Shown to every member of the workspace.
    pub name: String,
    pub availability: GuildAvailability,
    /// The listing says that the Agent hands in the values a workspace
    /// asks for with work. A workspace gives work that requires a value
    /// only to an Agent listed so.
    pub values: bool,
}

impl GuildListing {
    /// The listing of `share`. It carries the name the owner gave the
    /// Agent. A title made from a conversation is the owner's private
    /// matter and never stands in for one: without a name of the owner's
    /// choosing, the listing is told apart by the end of the share's id.
    pub fn of(
        share: &GuildShare,
        owner_given: Option<&str>,
        availability: GuildAvailability,
    ) -> Self {
        let name = owner_given
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(|name| name.chars().take(MAX_LISTING_NAME_CHARS).collect())
            .unwrap_or_else(|| unnamed(&share.share_id));
        Self {
            share_id: share.share_id.clone(),
            guild_workspace_id: share.guild_workspace_id.clone(),
            owner: share.owner.clone(),
            name,
            availability,
            values: false,
        }
    }
}

fn unnamed(share: &GuildShareId) -> String {
    let id: Vec<char> = share.as_str().chars().collect();
    let tail: String = id[id.len().saturating_sub(UNNAMED_ID_CHARS)..]
        .iter()
        .collect();
    format!("{UNNAMED} {tail}")
}

/// The name is the owner's own text and is not shown here.
impl fmt::Debug for GuildListing {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GuildListing")
            .field("share_id", &self.share_id)
            .field("guild_workspace_id", &self.guild_workspace_id)
            .field("availability", &self.availability)
            .finish_non_exhaustive()
    }
}

/// Why a workspace would not list a share. None of these is settled by
/// asking again at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildListingRefusal {
    /// Those who run the workspace's service have stopped the workspace.
    WorkspaceStopped,
    /// The workspace lists as many Agents as it may.
    WorkspaceFull,
    /// The share's owner is not a member the workspace lets work there.
    OwnerNotMember,
    /// The workspace is gone, or no longer works with this service.
    NotConnected,
    /// The workspace does not let this service list or withdraw Agents.
    NotPermitted,
    /// Refused for a reason this service does not tell apart.
    Other,
}

impl GuildListingRefusal {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorkspaceStopped => "workspace_stopped",
            Self::WorkspaceFull => "workspace_full",
            Self::OwnerNotMember => "owner_not_member",
            Self::NotConnected => "not_connected",
            Self::NotPermitted => "not_permitted",
            Self::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::WorkspaceStopped,
            Self::WorkspaceFull,
            Self::OwnerNotMember,
            Self::NotConnected,
            Self::NotPermitted,
            Self::Other,
        ]
        .into_iter()
        .find(|refusal| refusal.as_str() == value)
    }
}

/// What came of telling a workspace of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildListingAnswer {
    /// Listed as told. `agent_ref` is the workspace's own id for the
    /// listed Agent.
    Listed {
        agent_ref: String,
    },
    Refused(GuildListingRefusal),
    /// The workspace knows nothing of Agents that hand values in, and
    /// listed nothing. It lists the Agent when told nothing of that.
    NoValues,
    /// Nothing is known: not reached, not answered in time, not
    /// understood, or told to wait, at least as long as it said.
    Later(Option<Duration>),
}

/// What came of taking a share back from a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildWithdrawalAnswer {
    /// The share is not listed there, whether or not it ever was.
    Withdrawn,
    /// The workspace is not there for the caller it was asked as: it is
    /// gone, or no longer works with this service. That says nothing
    /// unless the workspace's service knows the caller.
    NotConnected,
    /// The workspace no longer lets this service withdraw Agents.
    NotPermitted,
    /// Refused for a reason this service does not tell apart.
    Refused,
    /// Nothing is known, as for a listing.
    Later(Option<Duration>),
}

/// Whether the workspaces' service knows this service by the identity it
/// calls with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildRecognition {
    Recognised,
    /// It answered, and not as to the service it has registered.
    Unrecognised,
    /// It did not answer.
    Unknown,
}

impl GuildRecognition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Recognised => "recognised",
            Self::Unrecognised => "unrecognised",
            Self::Unknown => "unknown",
        }
    }
}

/// How an Agent this service listed stands in its workspace now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStanding {
    /// On the workspace's list, taking work or not.
    Listed,
    /// Taken off the workspace's list.
    Removed,
    /// The workspace is not there for this service at present.
    NotConnected,
    /// Nothing is known, as for a listing.
    Unknown(Option<Duration>),
}

/// Where shares are listed. Every call is safe to make again: the same
/// listing told twice leaves one, and a share taken back twice stays so.
#[async_trait]
pub trait GuildDirectory: Send + Sync {
    /// Lists the share, or changes what its listing says. A share the
    /// workspace took off its list is put back on it by this.
    async fn list(&self, listing: &GuildListing) -> GuildListingAnswer;
    /// How the Agent the workspace knows as `agent_ref` stands there.
    /// Asking changes nothing.
    async fn standing(&self, guild_workspace_id: &str, agent_ref: &str) -> GuildStanding;
    /// Takes the share back. Needs nothing but the two ids, so it can be
    /// done once nothing else is known of the share.
    async fn withdraw(
        &self,
        guild_workspace_id: &str,
        share: &GuildShareId,
    ) -> GuildWithdrawalAnswer;
    async fn recognition(&self) -> GuildRecognition;
}

/// The names owners gave their Agents.
#[async_trait]
pub trait GuildListingNames: Send + Sync {
    /// The name `agent`'s owner chose for it. `Ok(None)` when the owner
    /// chose none, or no such Agent is left.
    async fn owner_given(&self, agent: &AgentId) -> Result<Option<String>, GuildShareError>;
}

/// The owner's own names among the stored titles.
pub struct StoredTitles<S: ?Sized>(pub Arc<S>);

#[async_trait]
impl<S: AgentTitleStore + ?Sized> GuildListingNames for StoredTitles<S> {
    async fn owner_given(&self, agent: &AgentId) -> Result<Option<String>, GuildShareError> {
        match self.0.agent_title(agent).await {
            Ok(title) => Ok(title
                .filter(|title| title.source == AgentTitleSource::User)
                .map(|title| title.title.as_str().to_owned())),
            Err(AgentTitleStoreError::Unavailable) => Err(GuildShareError::Unavailable),
            // A listing can go without its name: it is told again once
            // the name can be read.
            Err(_) => Ok(None),
        }
    }
}

/// Names with what looks like a credential taken out before a workspace
/// is told them. Every member of the workspace reads a listing's name.
pub struct ScreenedNames<N: ?Sized, S: ?Sized> {
    pub names: Arc<N>,
    pub screen: Arc<S>,
}

#[async_trait]
impl<N, S> GuildListingNames for ScreenedNames<N, S>
where
    N: GuildListingNames + ?Sized,
    S: GuildScreen + ?Sized,
{
    async fn owner_given(&self, agent: &AgentId) -> Result<Option<String>, GuildShareError> {
        let Some(name) = self.names.owner_given(agent).await? else {
            return Ok(None);
        };
        // A name that could not be looked through is not told. The share
        // is then listed as one whose owner gave it no name.
        Ok(self.screen.screened(&name).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guild_shares::GuildShareState;

    fn share(id: &str) -> GuildShare {
        let agent = AgentId("agt_1".into());
        GuildShare {
            share_id: GuildShareId(id.into()),
            owner: SubjectId::new("person-1"),
            guild_workspace_id: "wsp_1".into(),
            current_agent_id: agent.clone(),
            agent_lineage: vec![agent],
            state: GuildShareState::Active,
            mapping_version: 1,
            created_at: "2026-12-25T00:00:00Z".into(),
            updated_at: "2026-12-25T00:00:00Z".into(),
        }
    }

    #[test]
    fn a_listing_carries_the_owners_name_or_the_end_of_the_shares_id() {
        let shared = share("gsh_0123456789abcdef");
        let paused = GuildAvailability::Paused;
        let named = GuildListing::of(&shared, Some("  Release notes  "), paused);
        assert_eq!(named.name, "Release notes");
        assert_eq!(named.owner, shared.owner);
        assert_eq!(named.availability, paused);
        let open = GuildListing::of(&shared, None, GuildAvailability::Active);
        assert_eq!(open.availability, GuildAvailability::Active);
        for none in [None, Some(""), Some("   ")] {
            let unnamed = GuildListing::of(&shared, none, paused);
            assert_eq!(unnamed.name, "CMA Agent abcdef");
        }
        // An id shorter than the tail is all of the tail.
        let short = GuildListing::of(&share("gsh"), None, paused);
        assert_eq!(short.name, "CMA Agent gsh");
        // No longer than a workspace shows, counted in characters.
        let long = "名".repeat(MAX_LISTING_NAME_CHARS + 1);
        let cut = GuildListing::of(&shared, Some(&long), paused).name;
        assert_eq!(cut.chars().count(), MAX_LISTING_NAME_CHARS);
        // What the owner wrote is not shown where records are printed.
        let shown = format!("{named:?}");
        assert!(shown.contains("gsh_0123456789abcdef") && !shown.contains("Release"));
    }

    struct Given(Result<Option<String>, GuildShareError>);

    #[async_trait]
    impl GuildListingNames for Given {
        async fn owner_given(&self, _: &AgentId) -> Result<Option<String>, GuildShareError> {
            self.0.clone()
        }
    }

    /// Takes one word out, and cannot look through text that holds
    /// another.
    struct Screen;

    #[async_trait]
    impl GuildScreen for Screen {
        async fn screened(&self, text: &str) -> Option<String> {
            (!text.contains("unreadable")).then(|| text.replace("hidden", "[REDACTED]"))
        }
    }

    #[tokio::test]
    async fn a_name_is_looked_through_before_a_workspace_is_told_it() {
        let agent = AgentId("agt_1".into());
        let told = |given: Result<Option<&str>, GuildShareError>| {
            let names = ScreenedNames {
                names: Arc::new(Given(given.map(|name| name.map(str::to_owned)))),
                screen: Arc::new(Screen),
            };
            let agent = agent.clone();
            async move { names.owner_given(&agent).await }
        };
        let plain = told(Ok(Some("Release notes"))).await;
        assert_eq!(plain, Ok(Some("Release notes".into())));
        let cleaned = told(Ok(Some("key hidden here"))).await;
        assert_eq!(cleaned, Ok(Some("key [REDACTED] here".into())));

        // A name that could not be looked through is not told: the share
        // is listed as one whose owner gave it no name.
        let withheld = told(Ok(Some("an unreadable name"))).await;
        assert_eq!(withheld, Ok(None));
        let shared = share("gsh_0123456789abcdef");
        let paused = GuildAvailability::Paused;
        let listing = GuildListing::of(&shared, withheld.unwrap().as_deref(), paused);
        assert_eq!(listing.name, "CMA Agent abcdef");

        // No name is no name, and names that cannot be read are still
        // that, not a share without one.
        assert_eq!(told(Ok(None)).await, Ok(None));
        let failed = told(Err(GuildShareError::Unavailable)).await;
        assert_eq!(failed, Err(GuildShareError::Unavailable));
    }

    #[test]
    fn a_refusal_is_recorded_under_a_name_it_is_read_back_from() {
        for refusal in [
            GuildListingRefusal::WorkspaceStopped,
            GuildListingRefusal::WorkspaceFull,
            GuildListingRefusal::OwnerNotMember,
            GuildListingRefusal::NotConnected,
            GuildListingRefusal::NotPermitted,
            GuildListingRefusal::Other,
        ] {
            assert_eq!(GuildListingRefusal::parse(refusal.as_str()), Some(refusal));
        }
        assert_eq!(GuildListingRefusal::parse("stopped"), None);
        for availability in [GuildAvailability::Paused, GuildAvailability::Active] {
            let read = GuildAvailability::parse(availability.as_str());
            assert_eq!(read, Some(availability));
        }
        // A share the workspace took off its list is never what this
        // service set out to tell it.
        assert_eq!(GuildAvailability::parse("archived"), None);
    }
}
