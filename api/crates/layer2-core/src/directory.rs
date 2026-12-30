//! Read-only identity directory backed by an explicit store port.

use std::{collections::BTreeMap, sync::Arc};

use crate::{Caller, Capability, CoreError, Page, PageRequest, StoreError, SubjectId};

pub use cma_types::directory::{DirectoryQuery, PublicIdentity, RegisteredUser};

#[async_trait::async_trait]
pub trait UserDirectoryStore: Send + Sync {
    async fn observe(&self, identity: &PublicIdentity) -> Result<(), StoreError>;
    async fn user(&self, subject: &SubjectId) -> Result<Option<RegisteredUser>, StoreError>;
    async fn list(&self, query: &DirectoryQuery) -> Result<Page<RegisteredUser>, StoreError>;

    /// Resolve public names for identities on an already-authorized resource page.
    async fn display_names(
        &self,
        subjects: &[SubjectId],
    ) -> Result<BTreeMap<String, String>, StoreError> {
        let mut names = BTreeMap::new();
        for subject in subjects {
            if let Some(user) = self.user(subject).await? {
                if user.identity.subject != *subject {
                    return Err(StoreError::Malformed("directory identity mismatch".into()));
                }
                if let Some(name) = user.identity.display_name {
                    names.insert(subject.0.clone(), name);
                }
            }
        }
        Ok(names)
    }
}

pub struct UserDirectory {
    store: Arc<dyn UserDirectoryStore>,
}

impl UserDirectory {
    pub fn new(store: Arc<dyn UserDirectoryStore>) -> Arc<Self> {
        Arc::new(Self { store })
    }

    pub async fn observe(&self, identity: &PublicIdentity) -> Result<(), StoreError> {
        self.store.observe(identity).await
    }

    pub async fn user(&self, subject: &SubjectId) -> Result<Option<RegisteredUser>, StoreError> {
        self.store.user(subject).await
    }

    pub(crate) async fn exact_user(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<RegisteredUser>, StoreError> {
        Ok(self
            .user(subject)
            .await?
            .filter(|user| user.identity.subject == *subject))
    }

    /// Call only after authorizing access to the records bearing these subjects.
    /// This resolves names, without granting access to the directory itself.
    pub async fn display_names(
        &self,
        subjects: &[SubjectId],
    ) -> Result<BTreeMap<String, String>, StoreError> {
        if subjects.len() > 200 {
            return Err(StoreError::Malformed(
                "identity lookup exceeds page bound".into(),
            ));
        }
        if subjects.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut names = self.store.display_names(subjects).await?;
        if names
            .keys()
            .any(|key| !subjects.iter().any(|subject| &subject.0 == key))
        {
            return Err(StoreError::Malformed("directory identity mismatch".into()));
        }
        names.retain(|subject, name| !name.trim().is_empty() && name.trim() != subject);
        Ok(names)
    }

    /// Called only after the resource policy has authorized sharing management.
    /// Exposes only public identity fields, with a non-empty search and hard cap.
    pub(crate) async fn share_recipients(
        &self,
        text: &str,
    ) -> Result<Vec<PublicIdentity>, StoreError> {
        if text.trim().len() < 2 || text.len() > 128 {
            return Ok(Vec::new());
        }
        let query = DirectoryQuery {
            page: PageRequest {
                limit: 20,
                cursor: None,
            },
            text: Some(text.trim().to_owned()),
        };
        let result = self.store.list(&query).await?;
        Ok(result
            .items
            .into_iter()
            .take(20)
            .map(|u| u.identity)
            .collect())
    }

    pub async fn list(
        &self,
        caller: &Caller,
        query: &DirectoryQuery,
    ) -> Result<Page<RegisteredUser>, CoreError> {
        caller.require(Capability::ReadUserDirectory)?;
        query.validate()?;
        self.store
            .list(query)
            .await
            .map_err(|error| CoreError::RuntimeUnavailable(error.to_string()))
    }
}
