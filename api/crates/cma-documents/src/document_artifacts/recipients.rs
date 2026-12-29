use super::{DocumentError, DocumentService, DocumentShareRecipient, DocumentShareView};
use crate::{Caller, PublicIdentity, StoreError, SubjectId};
use std::{collections::BTreeMap, sync::Arc};

/// An authorized lookup of the public identities eligible for explicit grants.
#[async_trait::async_trait]
pub trait DocumentRecipientDirectory: Send + Sync {
    async fn display_names(
        &self,
        subjects: &[SubjectId],
    ) -> Result<BTreeMap<String, String>, StoreError>;
    async fn exact_user(&self, subject: &SubjectId) -> Result<Option<PublicIdentity>, StoreError>;
    async fn share_recipients(&self, text: &str) -> Result<Vec<PublicIdentity>, StoreError>;
}

impl From<PublicIdentity> for DocumentShareRecipient {
    // formal: no decision — Wrap the supplied value in its corresponding error or recipient type.
    fn from(identity: PublicIdentity) -> Self {
        Self {
            subject: identity.subject,
            display_name: identity.display_name,
        }
    }
}

impl DocumentService {
    // formal: no decision — Attach the supplied directory to the unpublished service.
    pub fn with_directory(
        mut self: Arc<Self>,
        directory: Arc<dyn DocumentRecipientDirectory>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("document directory is configured before sharing")
            .directory = Some(directory);
        self
    }

    // formal: blocked — Project current grants with optional directory names after authorizing the owner.
    pub async fn shares(
        &self,
        caller: &Caller,
        id: &str,
    ) -> Result<Vec<DocumentShareView>, DocumentError> {
        let grants = self.owner(caller, id).await?.shares;
        let mut names = if let Some(directory) = &self.directory {
            let subjects: Vec<_> = grants
                .iter()
                .map(|grant| SubjectId::new(&grant.subject))
                .collect();
            match directory.display_names(&subjects).await {
                Ok(names) => names,
                Err(_) => {
                    // The owner can still identify and revoke grants during a directory outage.
                    tracing::warn!(target: "layer2_core::document_artifacts::recipients", "document share display names unavailable");
                    Default::default()
                }
            }
        } else {
            Default::default()
        };
        Ok(grants
            .into_iter()
            .map(|grant| DocumentShareView {
                display_name: names.remove(&grant.subject),
                subject: grant.subject,
                permission: grant.permission,
            })
            .collect())
    }

    // formal: blocked — Resolve exact identities before search and exclude subjects being erased.
    pub async fn share_recipients(
        &self,
        caller: &Caller,
        id: &str,
        query: &str,
    ) -> Result<Vec<DocumentShareRecipient>, DocumentError> {
        self.owner(caller, id).await?;
        let directory = self.recipient_directory()?;
        // A known subject must be selectable even if it is outside the fuzzy
        // search's length bounds or would fall below its ranked result limit.
        if valid_recipient(caller, query) {
            let subject = SubjectId::new(query);
            if let Some(user) = directory
                .exact_user(&subject)
                .await
                .map_err(directory_error)?
            {
                let erasing = self.account_erasing(&subject, true).await?;
                return Ok(crate::rules::exact_recipient(user, erasing)
                    .into_iter()
                    .map(Into::into)
                    .collect());
            }
        }
        let matches = directory
            .share_recipients(query)
            .await
            .map_err(directory_error)?;
        let mut recipients = Vec::with_capacity(matches.len());
        for person in matches {
            if !valid_recipient(caller, person.subject.as_str()) {
                continue;
            }
            if !self.account_erasing(&person.subject, false).await? {
                recipients.push(person.into());
            }
        }
        Ok(recipients)
    }

    // formal: blocked — Check canonical identity, fresh account standing and registration in order.
    pub(super) async fn require_share_recipient(
        &self,
        caller: &Caller,
        subject: &str,
    ) -> Result<(), DocumentError> {
        if !valid_recipient(caller, subject) {
            return crate::rules::recipient_admission(false, false, false);
        }
        let subject = SubjectId::new(subject);
        let erasing = self.account_erasing(&subject, true).await?;
        let registered = !erasing
            && self
                .recipient_directory()?
                .exact_user(&subject)
                .await
                .map_err(directory_error)?
                .is_some();
        crate::rules::recipient_admission(true, erasing, registered)
    }

    // formal: blocked — Refuse recipient lookup when the directory is unavailable.
    fn recipient_directory(&self) -> Result<&dyn DocumentRecipientDirectory, DocumentError> {
        self.directory
            .as_deref()
            .ok_or(DocumentError::RecipientDirectoryUnavailable)
    }
}

// formal: core — Supply subject spelling, byte length and exact self-match. | rules::valid_recipient
fn valid_recipient(caller: &Caller, subject: &str) -> bool {
    crate::rules::valid_recipient(
        subject.len(),
        subject.is_ascii() && subject.trim() == subject && !subject.chars().any(char::is_control),
        subject == caller.subject.as_str(),
    )
}

// formal: blocked — Translate directory failures into a typed refusal.
fn directory_error(_: StoreError) -> DocumentError {
    tracing::warn!(target: "layer2_core::document_artifacts::recipients", "document share recipient lookup failed");
    DocumentError::RecipientDirectoryUnavailable
}
