use super::*;
use crate::guild_shares::{
    launch::{GuildLaunchGrantInsert, GuildLaunchUseStore},
    GuildShareError,
};
use std::sync::Mutex;

#[derive(Debug, PartialEq, Eq)]
enum Read {
    Grant(GuildLaunchGrantId),
    Share(GuildShareId),
    Clock,
    Open(GuildShareId),
    Owner(SubjectId),
}

type Calls = Arc<Mutex<Vec<Read>>>;

struct Grants {
    store: Arc<InMemoryGuildLaunchGrantStore>,
    calls: Calls,
}

#[async_trait]
impl GuildLaunchGrantStore for Grants {
    async fn now(&self) -> Result<String, GuildShareError> {
        self.calls.lock().unwrap().push(Read::Clock);
        self.store.now().await
    }
    async fn get(
        &self,
        id: &GuildLaunchGrantId,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        self.calls.lock().unwrap().push(Read::Grant(id.clone()));
        self.store.get(id).await
    }
    async fn insert(
        &self,
        _: &GuildLaunchGrant,
    ) -> Result<GuildLaunchGrantInsert, GuildShareError> {
        panic!("unexpected grant insertion")
    }
    async fn for_key(
        &self,
        _: &GuildShareId,
        _: &str,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        panic!("unexpected grant key read")
    }
    async fn active(&self, _: &GuildShareId) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        panic!("unexpected active grant read")
    }
    async fn list(
        &self,
        _: &GuildShareId,
        _: Option<&GuildLaunchGrant>,
        _: usize,
    ) -> Result<Vec<GuildLaunchGrant>, GuildShareError> {
        panic!("unexpected grant listing")
    }
    async fn end(
        &self,
        _: &GuildLaunchGrantId,
        _: GuildLaunchEndReason,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        panic!("unexpected grant ending")
    }
    async fn end_for_owner(&self, _: &SubjectId, _: &str) -> Result<usize, GuildShareError> {
        panic!("unexpected owner ending")
    }
    async fn end_if_given_by(
        &self,
        _: &GuildLaunchGrantId,
        _: &str,
    ) -> Result<bool, GuildShareError> {
        panic!("unexpected conditional ending")
    }
}

struct Shares {
    store: Arc<InMemoryGuildShareStore>,
    calls: Calls,
}

#[async_trait]
impl GuildShareStore for Shares {
    async fn get(&self, id: &GuildShareId) -> Result<Option<GuildShare>, GuildShareError> {
        self.calls.lock().unwrap().push(Read::Share(id.clone()));
        self.store.get(id).await
    }
    async fn insert(&self, _: &GuildShare) -> Result<(), GuildShareError> {
        panic!("unexpected share insertion")
    }
    async fn for_agent(
        &self,
        _: &SubjectId,
        _: &str,
        _: &AgentId,
    ) -> Result<Option<GuildShare>, GuildShareError> {
        panic!("unexpected Agent share read")
    }
    async fn list(
        &self,
        _: &SubjectId,
        _: Option<&GuildShareId>,
        _: usize,
    ) -> Result<Vec<GuildShare>, GuildShareError> {
        panic!("unexpected share listing")
    }
    async fn replace(&self, _: u64, _: &GuildShare) -> Result<(), GuildShareError> {
        panic!("unexpected share change")
    }
}

struct Uses {
    store: Arc<InMemoryGuildLaunchUseStore>,
    calls: Calls,
}

#[async_trait]
impl GuildLaunchUseStore for Uses {
    async fn open(&self, share: &GuildShareId) -> Result<Option<GuildLaunchUse>, GuildShareError> {
        self.calls.lock().unwrap().push(Read::Open(share.clone()));
        self.store.open(share).await
    }
    async fn for_key(
        &self,
        _: &GuildShareId,
        _: &str,
    ) -> Result<Option<GuildLaunchUse>, GuildShareError> {
        panic!("unexpected use key read")
    }
    async fn refuse(&self, _: &GuildLaunchUse) -> Result<GuildLaunchUse, GuildShareError> {
        panic!("unexpected use refusal")
    }
    async fn settle(&self, _: &GuildLaunchUse) -> Result<(), GuildShareError> {
        panic!("unexpected settlement")
    }
    async fn list(
        &self,
        _: &GuildLaunchGrantId,
        _: Option<&GuildLaunchUseId>,
        _: usize,
    ) -> Result<Vec<GuildLaunchUse>, GuildShareError> {
        panic!("unexpected use listing")
    }
}

struct Standing(Calls);

#[async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.0.lock().unwrap().push(Read::Owner(subject.clone()));
        Ok(false)
    }
}

#[tokio::test]
async fn recorded_grant_and_share_are_rechecked_before_resource_authority() {
    let fixture = Launches::granted().await;
    let command = fixture.queued().await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let standing = Arc::new(Standing(calls.clone()));
    let access = fixture
        .access
        .clone()
        .with_account_standing(standing.clone());
    let launches = Arc::new(GuildLaunchService::new(
        Arc::new(GuildShareService::new(
            Arc::new(Shares {
                store: fixture.shares.clone(),
                calls: calls.clone(),
            }),
            Arc::new(StoredAgents(fixture.store.clone())),
            standing.clone(),
            true,
        )),
        Arc::new(Grants {
            store: fixture.grants.clone(),
            calls: calls.clone(),
        }),
        Arc::new(Uses {
            store: fixture.uses.clone(),
            calls: calls.clone(),
        }),
        fixture.marks.clone(),
        standing,
        fixture.accounts.clone(),
        fixture.commands.clone(),
        fixture.store.clone(),
        policy(),
    ));
    let (authorizer, others) = fixture.authorizer(launches);
    assert!(matches!(
        authorizer.authorize_queued_command(&access, &command).await,
        Ok(QueuedCommandAuthorization::Execute(_))
    ));
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            Read::Grant(fixture.grant.grant_id.clone()),
            Read::Share(fixture.share.share_id.clone()),
            Read::Clock,
            Read::Open(fixture.share.share_id.clone()),
            Read::Owner(fixture.agent.owner.clone())
        ]
    );
    fixture.share_moved_on(GuildShareState::Active).await;
    assert!(revoked(
        authorizer.authorize_queued_command(&access, &command).await
    ));
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            Read::Grant(fixture.grant.grant_id.clone()),
            Read::Share(fixture.share.share_id.clone()),
            Read::Clock
        ]
    );
    assert!(revoked(
        authorizer
            .authorize_command_revival(&access, &command)
            .await
    ));
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            Read::Grant(fixture.grant.grant_id.clone()),
            Read::Share(fixture.share.share_id.clone()),
            Read::Clock
        ]
    );
    assert_eq!(others.0.load(Ordering::SeqCst), 0);
}
