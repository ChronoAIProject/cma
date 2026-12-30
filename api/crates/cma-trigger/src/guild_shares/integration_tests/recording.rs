use super::*;
use crate::guild_shares::{
    launch::{
        GuildArchiveTodo, GuildLaunchEnding, GuildLaunchEndingStore, GuildLaunchGrantInsert,
        GuildLaunchScan, GuildLaunchUseStore, InMemoryGuildLaunchEndingStore,
    },
    GuildShareError,
};
use layer2_core::account_presence::{AccountAnswer, AccountPresence, AccountPresenceUnknown};
use std::sync::Mutex;

#[derive(Debug, PartialEq, Eq)]
enum Read {
    Grant(GuildLaunchGrantId),
    Active(GuildShareId),
    Share(GuildShareId),
    Clock,
    Open(GuildShareId),
    Owner(SubjectId),
    Presence(Vec<SubjectId>),
    EndOwner(SubjectId, String),
    EndGrant(GuildLaunchGrantId, String),
    ScanUses,
    ScanActive,
    ScanStopping,
    Exhaust(GuildLaunchGrantId, u32),
    Owe(GuildLaunchGrantId),
    Finish(GuildLaunchGrantId),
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
    async fn active(
        &self,
        share: &GuildShareId,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        self.calls.lock().unwrap().push(Read::Active(share.clone()));
        self.store.active(share).await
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
    async fn end_for_owner(
        &self,
        owner: &SubjectId,
        until: &str,
    ) -> Result<usize, GuildShareError> {
        self.calls
            .lock()
            .unwrap()
            .push(Read::EndOwner(owner.clone(), until.to_owned()));
        self.store.end_for_owner(owner, until).await
    }
    async fn end_if_given_by(
        &self,
        grant: &GuildLaunchGrantId,
        until: &str,
    ) -> Result<bool, GuildShareError> {
        self.calls
            .lock()
            .unwrap()
            .push(Read::EndGrant(grant.clone(), until.to_owned()));
        self.store.end_if_given_by(grant, until).await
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
    refuse_open: bool,
}

#[async_trait]
impl GuildLaunchUseStore for Uses {
    async fn open(&self, share: &GuildShareId) -> Result<Option<GuildLaunchUse>, GuildShareError> {
        self.calls.lock().unwrap().push(Read::Open(share.clone()));
        if self.refuse_open {
            return Err(GuildShareError::Unavailable);
        }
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

fn recording_launches(
    fixture: &Launches,
    calls: &Calls,
    standing: Arc<Standing>,
    presence: Arc<dyn AccountPresence>,
    refuse_open: bool,
) -> Arc<GuildLaunchService> {
    Arc::new(GuildLaunchService::new(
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
            refuse_open,
        }),
        fixture.marks.clone(),
        standing,
        presence,
        fixture.commands.clone(),
        fixture.store.clone(),
        policy(),
    ))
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
    let launches = recording_launches(&fixture, &calls, standing, fixture.accounts.clone(), false);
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

struct Presence {
    calls: Calls,
    answer: Result<AccountAnswer, AccountPresenceUnknown>,
}

struct Ending {
    store: InMemoryGuildLaunchEndingStore,
    calls: Calls,
}

#[async_trait]
impl GuildLaunchEndingStore for Ending {
    async fn open_uses(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchUse>, GuildShareError> {
        self.calls.lock().unwrap().push(Read::ScanUses);
        self.store.open_uses(after, limit).await
    }

    async fn active(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError> {
        self.calls.lock().unwrap().push(Read::ScanActive);
        self.store.active(after, limit).await
    }

    async fn stopping(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError> {
        self.calls.lock().unwrap().push(Read::ScanStopping);
        self.store.stopping(after, limit).await
    }

    async fn exhaust(&self, grant: &GuildLaunchGrant, total: u32) -> Result<(), GuildShareError> {
        self.calls
            .lock()
            .unwrap()
            .push(Read::Exhaust(grant.grant_id.clone(), total));
        self.store.exhaust(grant, total).await
    }

    async fn owe(&self, todo: &GuildArchiveTodo) -> Result<(), GuildShareError> {
        self.calls
            .lock()
            .unwrap()
            .push(Read::Owe(todo.grant_id.clone()));
        self.store.owe(todo).await
    }

    async fn finish(&self, id: &GuildLaunchGrantId) -> Result<(), GuildShareError> {
        self.calls.lock().unwrap().push(Read::Finish(id.clone()));
        self.store.finish(id).await
    }
}

#[tokio::test]
async fn recorded_exhaustion_checks_share_and_open_use_before_ending() {
    for refuse_open in [true, false] {
        let fixture = Launches::used(3, 20).await;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let launches = recording_launches(
            &fixture,
            &calls,
            Arc::new(Standing(calls.clone())),
            fixture.accounts.clone(),
            refuse_open,
        );
        let store = Arc::new(Ending {
            store: InMemoryGuildLaunchEndingStore::over(
                fixture.grants.clone(),
                fixture.uses.clone(),
            ),
            calls: calls.clone(),
        });
        let ending = GuildLaunchEnding::new(launches, store.clone(), fixture.store.clone(), None);
        let round = ending.round().await;
        let share = &fixture.share.share_id;
        let grant = &fixture.grant.grant_id;
        let mut expected = vec![
            Read::ScanUses,
            Read::ScanActive,
            Read::Clock,
            Read::Share(share.clone()),
            Read::Open(share.clone()),
        ];
        if refuse_open {
            expected.push(Read::ScanStopping);
            assert_eq!(round.deferred, 1);
            assert_eq!(
                fixture.grants.get(grant).await.unwrap().unwrap(),
                fixture.grant
            );
            assert!(store.store.todos().is_empty());
        } else {
            expected.extend([
                Read::Exhaust(grant.clone(), 20),
                Read::ScanStopping,
                Read::Open(share.clone()),
                Read::Owe(grant.clone()),
                Read::Finish(grant.clone()),
            ]);
            assert_eq!(round.deferred, 0);
            assert_eq!(
                fixture
                    .grants
                    .get(grant)
                    .await
                    .unwrap()
                    .unwrap()
                    .end
                    .unwrap()
                    .reason,
                GuildLaunchEndReason::Exhausted
            );
        }
        assert_eq!(*calls.lock().unwrap(), expected);
    }
}

#[async_trait]
impl AccountPresence for Presence {
    async fn present(
        &self,
        subjects: &[SubjectId],
    ) -> Result<Vec<AccountAnswer>, AccountPresenceUnknown> {
        self.calls
            .lock()
            .unwrap()
            .push(Read::Presence(subjects.to_vec()));
        self.answer.map(|answer| vec![answer])
    }
}

#[tokio::test]
async fn recorded_owner_presence_precedes_any_timestamp_fenced_withdrawal() {
    use crate::guild_shares::launch::GuildLaunchReadiness;

    for answer in [
        Err(AccountPresenceUnknown),
        Ok(AccountAnswer::PRESENT),
        Ok(AccountAnswer::ABSENT),
        Ok(AccountAnswer::back_since(1)),
    ] {
        let fixture = Launches::granted().await;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let standing = Arc::new(Standing(calls.clone()));
        let presence = Arc::new(Presence {
            calls: calls.clone(),
            answer,
        });
        let launches = recording_launches(&fixture, &calls, standing, presence, false);
        let outcome = launches.ready(&fixture.share.share_id, WORKSPACE).await;

        let mut expected = vec![
            Read::Share(fixture.share.share_id.clone()),
            Read::Active(fixture.share.share_id.clone()),
            Read::Clock,
            Read::Owner(fixture.grant.owner.clone()),
            Read::Open(fixture.share.share_id.clone()),
            Read::Presence(vec![fixture.grant.owner.clone()]),
        ];
        match answer {
            Ok(AccountAnswer::PRESENT) => assert_eq!(outcome, Ok(GuildLaunchReadiness::Ready)),
            Ok(AccountAnswer::ABSENT) => {
                assert_eq!(outcome, Err(GuildLaunchStartError::Unavailable));
                expected.push(Read::EndOwner(fixture.grant.owner.clone(), SOON.into()));
            }
            Ok(_) => {
                assert_eq!(outcome, Err(GuildLaunchStartError::Unavailable));
                expected.push(Read::EndGrant(fixture.grant.grant_id.clone(), SOON.into()));
            }
            Err(_) => assert_eq!(outcome, Err(GuildLaunchStartError::Unavailable)),
        }
        assert_eq!(std::mem::take(&mut *calls.lock().unwrap()), expected);
        let current = fixture
            .grants
            .get(&fixture.grant.grant_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            current.state == GuildLaunchGrantState::Active,
            matches!(answer, Err(_) | Ok(AccountAnswer::PRESENT))
        );
    }
}
