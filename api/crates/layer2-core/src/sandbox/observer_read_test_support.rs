//! Synthetic read and membership fixtures for the mounted Observation tests.

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime},
};

use super::command_test_support::{caller, insert_hierarchy, NOW};
use super::store::{
    AgentLogStore, AgentResponseLogStore, AgentResponseLogWindow, AgentStore, InMemorySandboxStore,
    SandboxStoreError,
};
use super::{Agent, AgentLogEntry, AgentLogKind, AgentStatus, TypedFailure};
use crate::{resource_access::*, AgentId, Caller, SubjectId};

pub async fn replace_history(
    store: &InMemorySandboxStore,
    mut agent: Agent,
    kinds: Vec<AgentLogKind>,
    conversation_id: Option<&str>,
    generation: Option<u64>,
    active_turn: Option<u64>,
) -> Agent {
    agent.conversation.conversation_id = conversation_id.map(str::to_owned);
    agent.conversation.runtime_generation = generation;
    agent.conversation.active_turn = active_turn;
    agent.conversation.last_seq = kinds.len() as u64 + 1;
    agent.status = if active_turn.is_some() {
        AgentStatus::Working
    } else if conversation_id.is_some() {
        AgentStatus::Ready
    } else {
        agent.status
    };
    agent.revision += 1;
    store.save_agent(1, agent.clone()).await.unwrap();
    for kind in kinds {
        store
            .append_agent_log(&agent.id, NOW.into(), kind)
            .await
            .unwrap();
    }
    agent
}

pub async fn fixture() -> (InMemorySandboxStore, ResourceTarget) {
    let store = InMemorySandboxStore::default();
    insert_hierarchy(
        &store,
        "agent",
        "worktree",
        "workspace",
        "sandbox",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    (
        store,
        ResourceTarget::Agent {
            agent_id: AgentId("agent".into()),
        },
    )
}

#[derive(Clone)]
pub enum Reply {
    Role(OrganizationRole),
    Missing,
    Outage,
    Foreign,
    Stale,
}
pub struct Authority {
    pub reply: Mutex<Reply>,
    pub calls: AtomicUsize,
    pub gate: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
}
pub fn context(subject: &str) -> CallerContext {
    CallerContext {
        credential_source: crate::resource_access::CredentialSource::Retained,
        caller: caller(subject, true),
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: SubjectId::new(subject),
            credential_id: "request".into(),
        },
        actor: ResourceActor::Api {
            subject: SubjectId::new(subject),
            delegation_id: None,
        },
        memberships: Vec::new(),
    }
}
#[async_trait::async_trait]
impl OrganizationAuthority for Authority {
    async fn organization_context(
        &self,
        caller: &Caller,
        credential: &str,
        organization: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        assert_eq!(credential, "request-credential");
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some((entered, resume)) = &self.gate {
            entered.notify_one();
            resume.notified().await;
        }
        let reply = self.reply.lock().unwrap().clone();
        let (role, age) = match reply {
            Reply::Role(role) => (role, Duration::ZERO),
            Reply::Missing => return Err(MembershipError::NotMember),
            Reply::Outage => return Err(MembershipError::Unavailable),
            Reply::Foreign => (OrganizationRole::Admin, Duration::ZERO),
            Reply::Stale => (OrganizationRole::Admin, Duration::from_secs(1)),
        };
        let mut evidence = context(caller.subject.as_str());
        if matches!(reply, Reply::Foreign) {
            evidence.credential.issuer = "https://other.test".into();
        }
        let now = SystemTime::now() - age;
        evidence.memberships.push(
            OrganizationMembership::new(
                evidence.credential.clone(),
                organization.clone(),
                role,
                now,
                now + MAX_MEMBERSHIP_AGE,
            )
            .unwrap(),
        );
        Ok(evidence)
    }
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        unreachable!("presentation inventory cannot authorize shares")
    }
}
pub async fn setup(
    reply: Reply,
) -> (
    Arc<InMemorySandboxStore>,
    Arc<Authority>,
    ResourceAccessService,
    ResourceSelector,
) {
    let (store, _) = fixture().await;
    let store = Arc::new(store);
    let authority = Arc::new(Authority {
        reply: Mutex::new(reply),
        calls: AtomicUsize::new(0),
        gate: None,
    });
    let service = ResourceAccessService::new(store.clone(), authority.clone());
    (
        store,
        authority,
        service,
        ResourceSelector::Agent {
            agent_id: AgentId("agent".into()),
        },
    )
}
pub fn create(selector: &ResourceSelector, key: &str) -> ShareCommand {
    ShareCommand {
        selector: selector.clone(),
        change: ShareChange::Create {
            target_org_id: SubjectId::new("org"),
            mode: ShareMode::View,
        },
        expected_share_revision: None,
        idempotency_key: key.into(),
    }
}
pub fn revoke(selector: &ResourceSelector, share: &ResourceShare) -> ShareCommand {
    ShareCommand {
        selector: selector.clone(),
        change: ShareChange::Revoke {
            share_id: share.id.clone(),
        },
        expected_share_revision: Some(share.revision),
        idempotency_key: "revoke".into(),
    }
}

pub async fn history(store: &InMemorySandboxStore) -> Agent {
    let agent = store
        .get_agent(&AgentId("agent".into()))
        .await
        .unwrap()
        .unwrap();
    replace_history(
        store,
        agent,
        vec![
            AgentLogKind::ConversationOpened {
                conversation_id: "private-native-id".into(),
                runtime_generation: 7,
            },
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: Some("private-origin".into()),
            },
            AgentLogKind::TurnMetadataSet {
                turn_sequence: 3,
                metadata: [("private".into(), "private-metadata".into())].into(),
            },
            AgentLogKind::OwnerMessage {
                content: "Please review".into(),
            },
            AgentLogKind::AgentMessage {
                content: "Review complete".into(),
            },
            AgentLogKind::SignInRequired {
                url: "https://private-sign-in.test".into(),
                code: Some("private-code".into()),
                message: None,
            },
            AgentLogKind::Usage {
                input_tokens: 5,
                output_tokens: 8,
                context_used: 13,
                context_window: None,
            },
            AgentLogKind::TurnFailed {
                turn_sequence: 3,
                failure: TypedFailure {
                    class: "runtime_failed".into(),
                    detail: "private-host and private-path".into(),
                },
            },
        ],
        Some("private-native-id"),
        Some(7),
        None,
    )
    .await
}

pub struct Source {
    entries: Vec<AgentLogEntry>,
    mode: &'static str,
    pub calls: AtomicUsize,
    pub indexed_calls: AtomicUsize,
    pub indexed_delay: Duration,
    pub window_delay: Duration,
    pub gate: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
}

#[async_trait::async_trait]
impl AgentResponseLogStore for Source {
    async fn agent_output_reader(
        &self,
        _: &Agent,
        _: Option<u64>,
    ) -> Result<
        Option<Box<dyn crate::sandbox::store::indexed::AgentOutputReader + '_>>,
        SandboxStoreError,
    > {
        self.indexed_calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.indexed_delay).await;
        match self.mode {
            "indexed-quarantine" => Err(SandboxStoreError::Corrupt("quarantined index".into())),
            "indexed-unavailable" => Err(SandboxStoreError::Unavailable(
                "private source error".into(),
            )),
            _ => Ok(None),
        }
    }

    async fn agent_response_log_window(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.window_delay).await;
        if let Some((entered, resume)) = &self.gate {
            entered.notify_one();
            resume.notified().await;
        }
        if self.mode == "fallback" {
            return Ok(None);
        }
        if self.mode == "unavailable" {
            return Err(SandboxStoreError::Unavailable(
                "private source error".into(),
            ));
        }
        if self.mode == "quarantine" {
            return Err(SandboxStoreError::Corrupt("quarantined".into()));
        }
        let mut entries = if turn.is_some() {
            self.entries.clone()
        } else {
            vec![]
        };
        if self.mode == "gap" {
            entries.remove(1);
        }
        if self.mode == "model" {
            if let AgentLogKind::TurnStarted { model, .. } = &mut entries[0].kind {
                *model = None;
            }
        }
        if self.mode == "truncated" {
            entries.pop();
        }
        if self.mode == "foreign" {
            entries[0].agent_id = AgentId("foreign".into());
        }
        Ok(Some(AgentResponseLogWindow {
            through: agent.conversation.last_seq - u64::from(self.mode == "head"),
            turn_sequence: if self.mode == "binding" {
                Some(4)
            } else {
                turn
            },
            entries,
        }))
    }
}

pub async fn source(store: &InMemorySandboxStore, id: &AgentId, mode: &'static str) -> Source {
    let mut entries = store.agent_log(id, 2, 200).await.unwrap();
    if let AgentLogKind::TurnStarted { model, .. } = &mut entries[0].kind {
        *model = Some("retained-model".into());
    }
    Source {
        entries,
        mode,
        calls: AtomicUsize::new(0),
        indexed_calls: AtomicUsize::new(0),
        indexed_delay: Duration::ZERO,
        window_delay: Duration::ZERO,
        gate: None,
    }
}
