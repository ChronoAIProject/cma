//! Encrypted MongoDB persistence for browser/OIDC authentication authority.

use std::time::{Duration, SystemTime};

use layer2_core::{Authorization, StoreError, SubjectId};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, DateTime, Document},
    options::IndexOptions,
    Client, Collection, IndexModel,
};
use serde::{Deserialize, Serialize};

use crate::auth::{
    persistence::{
        ApiBearerCustody, AuthStore, BrowserLogin, DurableSubjectTokens, LoginAttempt,
        SecretDigest, SecretValue, SubjectAuthState, SubjectRefreshLease,
    },
    profile::Profile,
};

use super::{
    durability::majority_collection,
    encryption::{AuthCipher, AuthEncryptionKey, CipherEnvelope},
    schema::{self, DOCUMENT_SCHEMA_VERSION},
};

pub(super) const BROWSER_LOGINS: &str = "auth_browser_logins";
pub(super) const LOGIN_ATTEMPTS: &str = "auth_login_attempts";
pub(super) const SUBJECTS: &str = "auth_subjects";
pub(super) const API_BEARERS: &str = "auth_api_bearers";
pub(super) const ACTOR_LINKS: &str = "auth_actor_links";
pub(super) const PROXY_GRANTS: &str = "auth_nyxid_proxy_grants";
pub(super) const AUTH_COLLECTIONS: &[&str] = &[
    BROWSER_LOGINS,
    LOGIN_ATTEMPTS,
    SUBJECTS,
    API_BEARERS,
    ACTOR_LINKS,
    PROXY_GRANTS,
];
const EXPIRY_INDEX: &str = "expires_at_ttl";
const LOGIN_KIND: &str = "login-attempt";
const SUBJECT_KIND: &str = "subject-auth";

#[path = "auth_actor_links.rs"]
mod actor_links;
#[path = "auth_api_bearers.rs"]
mod api_bearers;
#[path = "auth_retirement_wake.rs"]
mod authorization_writes;
#[path = "auth_browser_logins.rs"]
mod browser_logins;
#[path = "auth_browser_session.rs"]
mod browser_session;
#[path = "auth_login_documents.rs"]
mod login_documents;
#[path = "auth_proxy_grants.rs"]
mod proxy_grants;
#[path = "auth_subject_documents.rs"]
mod subject_documents;

#[path = "auth_browser_documents.rs"]
mod browser_documents;
use browser_documents::{BrowserLoginDoc, LoginAttemptDoc};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SubjectDoc {
    #[serde(rename = "_id")]
    subject: String,
    document_schema_version: i64,
    incarnation: String,
    revision: u64,
    token_generation: u64,
    #[serde(deserialize_with = "required_refresh_lease")]
    refresh_lease: Option<RefreshLeaseDoc>,
    authorization: Authorization,
    profile: Profile,
    access_token: Option<CipherEnvelope>,
    refresh_token: Option<CipherEnvelope>,
    token_expires_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    access_binding_id: Option<CipherEnvelope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    access_signing_key: Option<CipherEnvelope>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RefreshLeaseDoc {
    holder: String,
    expires_at: DateTime,
}

fn required_refresh_lease<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<RefreshLeaseDoc>, D::Error> {
    Option::deserialize(deserializer)
}

/// Durable authentication store. Resource credential custody is intentionally
/// a separate concern owned by the replacement resource service.
pub struct MongoAuthStore {
    client: Client,
    sign_in_wake: std::sync::OnceLock<tokio::sync::mpsc::Sender<SubjectId>>,
    browser_logins: Collection<BrowserLoginDoc>,
    login_attempts: Collection<LoginAttemptDoc>,
    subjects: Collection<SubjectDoc>,
    api_bearers: Collection<api_bearers::ApiBearerDoc>,
    actor_links: Collection<actor_links::ActorLinkDoc>,
    proxy_grants: Collection<proxy_grants::ProxyGrantDoc>,
    cipher: AuthCipher,
}

impl MongoAuthStore {
    pub(crate) fn sign_in_wakes(&self) -> Result<tokio::sync::mpsc::Receiver<SubjectId>, String> {
        let (send, receive) = tokio::sync::mpsc::channel(32);
        self.sign_in_wake
            .set(send)
            .map_err(|_| "browser sign-in receiver already installed".to_owned())?;
        Ok(receive)
    }

    #[cfg(test)]
    pub(crate) async fn open(
        client: &Client,
        database: &str,
        deployment: &str,
        encryption_key: &AuthEncryptionKey,
    ) -> Result<Self, StoreError> {
        let database = client.database(database);
        Self::prepare_schema(&database).await?;
        Self::handles(&database, deployment, encryption_key)
    }

    pub(super) async fn prepare_schema(database: &mongodb::Database) -> Result<(), StoreError> {
        schema::ensure_collections(database, AUTH_COLLECTIONS).await?;
        let browser_logins: Collection<Document> = majority_collection(database, BROWSER_LOGINS);
        let login_attempts: Collection<Document> = majority_collection(database, LOGIN_ATTEMPTS);
        let api_bearers: Collection<Document> = majority_collection(database, API_BEARERS);
        let actor_links: Collection<Document> = majority_collection(database, ACTOR_LINKS);
        let expiry = || {
            IndexModel::builder()
                .keys(doc! { "expires_at": 1 })
                .options(
                    IndexOptions::builder()
                        .name(EXPIRY_INDEX.to_owned())
                        .expire_after(Duration::ZERO)
                        .build(),
                )
                .build()
        };
        crate::store::schema::startup_indexes(&browser_logins, [expiry()])
            .await
            .map_err(|error| StoreError::Unavailable(format!("browser login index: {error}")))?;
        crate::store::schema::startup_indexes(&login_attempts, [expiry()])
            .await
            .map_err(|error| StoreError::Unavailable(format!("login attempt index: {error}")))?;
        crate::store::schema::startup_indexes(&api_bearers, [expiry()])
            .await
            .map_err(|_| StoreError::Unavailable("API bearer custody expiry index".into()))?;
        Self::ensure_bearer_subject_index(&api_bearers).await?;
        crate::store::schema::startup_indexes(
            &actor_links,
            [IndexModel::builder()
                .keys(doc! {"link_id":1})
                .options(IndexOptions::builder().unique(true).build())
                .build()],
        )
        .await
        .map_err(|_| StoreError::Unavailable("actor link identity index".into()))?;
        crate::store::schema::startup_indexes(
            &actor_links,
            [IndexModel::builder()
                .keys(doc! {"active":1,"wakeup_due_at":1,"_id":1})
                .build()],
        )
        .await
        .map_err(|_| StoreError::Unavailable("actor wakeup index".into()))?;
        Ok(())
    }

    pub(super) fn handles(
        database: &mongodb::Database,
        deployment: &str,
        encryption_key: &AuthEncryptionKey,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            client: database.client().clone(),
            sign_in_wake: Default::default(),
            browser_logins: majority_collection(database, BROWSER_LOGINS),
            login_attempts: majority_collection(database, LOGIN_ATTEMPTS),
            subjects: majority_collection(database, SUBJECTS),
            api_bearers: majority_collection(database, API_BEARERS),
            actor_links: majority_collection(database, ACTOR_LINKS),
            proxy_grants: majority_collection(database, PROXY_GRANTS),
            cipher: AuthCipher::new(deployment, encryption_key)?,
        })
    }
}

#[async_trait::async_trait]
impl AuthStore for MongoAuthStore {
    fn wake_waiting_creations(&self, owner: &SubjectId) {
        // A full or closed queue leaves the durable retry in place.
        if let Some(wake) = self.sign_in_wake.get() {
            let _ = wake.try_send(owner.clone());
        }
    }

    // formal: blocked — Read the owner's operation once, then pass the requested id and owner, expected status and service, and observed row and connection to cma-auth. | async, MongoDB | Decided by access_request::waiting_evidence. | store::agent_lifecycle_operations::sign_in::tests::sign_in_wake_from_access_rediscovers_the_same_waiting_operation_and_agent
    async fn waiting_for_access(&self, owner: &SubjectId, id: &str) -> Result<bool, StoreError> {
        use cma_auth::access_request::{waiting_evidence, WaitingConnection, WaitingRow};
        use cma_sandbox_ops::sign_in_wake::{CMA_CREDENTIALS, WAITING_FOR_CONNECTION};
        let database = self.client.database(&self.subjects.namespace().db);
        let store = super::agent_lifecycle_operations::MongoAgentLifecycleStore::handles(&database);
        let row = store.read_for_owner(owner, id).await?;
        let observed = row.as_ref().map(|row| WaitingRow {
            id: &row.id,
            owner: &row.owner,
            status: &row.status,
            connection: row.connection.as_ref().map(|c| WaitingConnection {
                services: &c.services,
                repository_access: c.repository_access.is_some(),
                repository_scope_repair: c.repository_scope_repair.is_some(),
            }),
        });
        Ok(waiting_evidence(
            id,
            owner.as_str(),
            WAITING_FOR_CONNECTION,
            CMA_CREDENTIALS,
            observed,
        ))
    }

    async fn due_actor_wakeups(
        &self,
        due_before: u64,
        limit: usize,
    ) -> Result<Vec<crate::auth::actor_links::ActorLinkRecord>, StoreError> {
        self.actor_wakeups_due(due_before, limit).await
    }
    async fn due_actor_links(
        &self,
        renewed_before: u64,
        after_actor_key: Option<&str>,
        limit: usize,
    ) -> Result<Vec<crate::auth::actor_links::ActorLinkRecord>, StoreError> {
        self.actor_links_due(renewed_before, after_actor_key, limit)
            .await
    }
    async fn actor_link_for_actor(
        &self,
        actor_key: &str,
    ) -> Result<Option<crate::auth::actor_links::ActorLinkRecord>, StoreError> {
        self.read_actor_link(doc! {"_id":actor_key}).await
    }
    async fn actor_link_by_id(
        &self,
        link_id: &str,
    ) -> Result<Option<crate::auth::actor_links::ActorLinkRecord>, StoreError> {
        self.read_actor_link(doc! {"link_id":link_id}).await
    }
    async fn replace_actor_link(
        &self,
        expected_revision: Option<u64>,
        link: crate::auth::actor_links::ActorLinkRecord,
    ) -> Result<bool, StoreError> {
        self.write_actor_link(expected_revision, link).await
    }
    async fn insert_api_bearer(&self, custody: ApiBearerCustody) -> Result<bool, StoreError> {
        self.insert_api_bearer_record(custody).await
    }

    async fn insert_proxy_grant(
        &self,
        grant: crate::auth::nyxid_proxy::ProxyGrant,
    ) -> Result<bool, StoreError> {
        self.insert_proxy_grant_record(grant).await
    }

    async fn proxy_grant(
        &self,
        id: &[u8; 32],
    ) -> Result<Option<crate::auth::nyxid_proxy::ProxyGrant>, StoreError> {
        self.read_proxy_grant_record(id).await
    }

    async fn api_bearer(&self, id: &SecretDigest) -> Result<Option<ApiBearerCustody>, StoreError> {
        self.read_api_bearer_record(id).await
    }

    async fn put_login_attempt(&self, attempt: LoginAttempt) -> Result<(), StoreError> {
        self.login_attempts
            .insert_one(self.login_to_doc(attempt)?)
            .await
            .map_err(|error| StoreError::Unavailable(format!("store login attempt: {error}")))?;
        Ok(())
    }

    async fn take_login_attempt(
        &self,
        id: &SecretDigest,
        browser_binding: &SecretDigest,
    ) -> Result<Option<LoginAttempt>, StoreError> {
        let mut filter = attempt_filter(id, browser_binding);
        filter.insert(
            "service_authorization",
            doc! { "$not": { "$type": "object" } },
        );
        if let Some(document) = self
            .login_attempts
            .find_one_and_delete(filter)
            .await
            .map_err(|error| StoreError::Unavailable(format!("take login attempt: {error}")))?
        {
            return self.login_from_doc(document).map(Some);
        }
        self.take_bound_service_authorization(id, browser_binding)
            .await
    }

    async fn reserve_browser_login(
        &self,
        id: SecretDigest,
        expires_at: SystemTime,
    ) -> Result<bool, StoreError> {
        self.reserve_browser_login_record(id, expires_at).await
    }
    async fn renew_browser_login(
        &self,
        binding: &SecretDigest,
        expires_at: SystemTime,
    ) -> Result<bool, StoreError> {
        self.renew_browser_login_record(binding, expires_at).await
    }
    async fn complete_browser_login(
        &self,
        binding: &SecretDigest,
        login: BrowserLogin,
        explicit_started_at: Option<SystemTime>,
    ) -> Result<bool, StoreError> {
        let subject = login.subject.clone();
        let committed = self
            .complete_browser_login_record(binding, login, explicit_started_at)
            .await?;
        if committed {
            self.wake_waiting_creations(&subject);
        }
        Ok(committed)
    }
    async fn revoke_browser_binding(&self, id: &SecretDigest) -> Result<(), StoreError> {
        self.revoke_browser_custody(id, true, true).await
    }
    async fn browser_sign_in_preference(
        &self,
        binding: &SecretDigest,
        started_at: SystemTime,
    ) -> Result<bool, StoreError> {
        self.read_browser_preference(binding, started_at).await
    }
    async fn logout_browser_custody(
        &self,
        id: &SecretDigest,
        binding_cookie: bool,
        suppress: bool,
    ) -> Result<(), StoreError> {
        self.revoke_browser_custody(id, binding_cookie, suppress)
            .await
    }
    #[cfg(test)]
    async fn put_browser_login(&self, login: BrowserLogin) -> Result<(), StoreError> {
        self.put_browser_login_record(login).await
    }
    async fn browser_login(&self, id: &SecretDigest) -> Result<Option<BrowserLogin>, StoreError> {
        self.browser_login_record(id).await
    }
    async fn browser_session(
        &self,
        id: &SecretDigest,
    ) -> Result<Option<(BrowserLogin, Option<SubjectAuthState>)>, StoreError> {
        self.browser_session_record(id).await
    }
    async fn delete_browser_login(&self, id: &SecretDigest) -> Result<(), StoreError> {
        self.delete_browser_login_record(id).await
    }

    async fn access_mark(&self, owner: &SubjectId) -> Result<Option<String>, StoreError> {
        self.take_access_mark(owner).await
    }

    async fn publish_fetched_access(
        &self,
        mark: &str,
        previous: cma_auth::SignInSubject<'_>,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        self.publish_marked_access(mark, previous, state).await
    }

    async fn erasure_binding(
        &self,
        deletion: &layer2_core::account_deletion::AccountDeletion,
    ) -> Result<Option<cma_auth::AccessHandle>, StoreError> {
        self.read_erasure_binding(deletion).await
    }

    async fn insert_subject(&self, state: SubjectAuthState) -> Result<bool, StoreError> {
        self.write_auth_subject(cma_auth::SignInSubject::Absent, state)
            .await
    }

    async fn replace_unfenced_subject(&self, state: SubjectAuthState) -> Result<bool, StoreError> {
        self.write_auth_subject(cma_auth::SignInSubject::Unfenced, state)
            .await
    }

    async fn replace_subject(
        &self,
        expected_incarnation: &str,
        expected_revision: u64,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        self.write_auth_subject(
            cma_auth::SignInSubject::Current {
                incarnation: expected_incarnation,
                revision: expected_revision,
            },
            state,
        )
        .await
    }

    async fn subject(&self, subject: &SubjectId) -> Result<Option<SubjectAuthState>, StoreError> {
        self.subjects
            .clone_with_type::<mongodb::bson::Document>()
            .find_one(doc! { "_id": subject.as_str() })
            .await
            .map_err(|error| StoreError::Unavailable(format!("read subject auth: {error}")))?
            .map(|document| self.subject_from_document(document))
            .transpose()
    }
}

fn attempt_filter(id: &SecretDigest, binding: &SecretDigest) -> Document {
    doc! {
        "_id": binary(*id.as_bytes()),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "browser_binding": binary(*binding.as_bytes()),
    }
}

fn binary(bytes: [u8; 32]) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes: bytes.to_vec(),
    }
}

fn digest(value: &Binary, description: &str) -> Result<SecretDigest, StoreError> {
    if value.subtype != BinarySubtype::Generic {
        return Err(StoreError::Malformed(format!(
            "{description} has an unsupported BSON subtype"
        )));
    }
    let bytes = value.bytes.as_slice().try_into().map_err(|_| {
        StoreError::Malformed(format!("{description} must contain exactly 32 bytes"))
    })?;
    Ok(SecretDigest::from_bytes(bytes))
}

#[cfg(test)]
#[path = "auth_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "auth_refresh_tests.rs"]
mod refresh_tests;

#[cfg(test)]
#[path = "auth_api_bearer_tests.rs"]
mod api_bearer_tests;

#[cfg(test)]
#[path = "auth_browser_review_tests.rs"]
mod browser_review_tests;
