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

    // formal: blocked — DocumentRecipientDirectory::display_names supplies the map or an error, and BTreeMap::remove reads names using the actual grant subject. share_display handles an outage, and grant_views binds every original grant to its ordered output, including missing names.
    pub async fn shares(
        &self,
        caller: &Caller,
        id: &str,
    ) -> Result<Vec<DocumentShareView>, DocumentError> {
        let grants = self.owner(caller, id).await?.shares;
        let read = if let Some(directory) = &self.directory {
            let subjects: Vec<_> = grants
                .iter()
                .map(|grant| SubjectId::new(&grant.subject))
                .collect();
            Some(directory.display_names(&subjects).await)
        } else {
            None
        };
        let (names, warn) = crate::rules::share_display(read);
        if warn {
            // The owner can still identify and revoke grants during a directory outage.
            tracing::warn!(target: "layer2_core::document_artifacts::recipients", "document share display names unavailable");
        }
        let mut names = names.unwrap_or_default();
        let observed = grants
            .into_iter()
            .map(|grant| {
                let name = names.remove(&grant.subject);
                (grant, name)
            })
            .collect();
        Ok(crate::rules::grant_views(observed))
    }

    // formal: blocked — DocumentRecipientDirectory::exact_user and share_recipients supply directory results, and DocumentAccountStanding supplies erasure. exact_recipient_query, exact_recipient_standing and fuzzy_recipient_standing fix the lookup and standing mode. recipient_selection prevents fuzzy fallback on an erasing exact hit. fuzzy_recipient gates rows in their supplied order.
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
        let hit = if let Some(subject) =
            crate::rules::exact_recipient_query(caller.subject.as_str(), query)
        {
            directory
                .exact_user(&SubjectId::new(subject))
                .await
                .map_err(directory_error)?
        } else {
            None
        };
        let erasing = match crate::rules::exact_recipient_standing(&hit, query) {
            Some((subject, fresh)) => {
                self.account_erasing(&SubjectId::new(subject), fresh)
                    .await?
            }
            None => false,
        };
        if let Some(selected) = crate::rules::recipient_selection(hit, erasing) {
            return Ok(selected.into_iter().map(Into::into).collect());
        }
        let matches = directory
            .share_recipients(query)
            .await
            .map_err(directory_error)?;
        let mut recipients = Vec::with_capacity(matches.len());
        for person in matches {
            let Some((subject, fresh)) = crate::rules::fuzzy_recipient_standing(
                caller.subject.as_str(),
                person.subject.as_str(),
            ) else {
                recipients.push(None);
                continue;
            };
            let erasing = self
                .account_erasing(&SubjectId::new(subject), fresh)
                .await?;
            recipients.push(
                crate::rules::fuzzy_recipient(
                    caller.subject.as_str(),
                    person.subject.as_str(),
                    erasing,
                )
                .then(|| person.into()),
            );
        }
        Ok(crate::rules::ordered_results(recipients))
    }

    // formal: blocked — DocumentAccountStanding::authoritative supplies fresh erasure status and DocumentRecipientDirectory::exact_user supplies registration. recipient_lookup gives erasure precedence over directory access, and grant_admission checks canonicality and registration.
    pub(super) async fn require_share_recipient(
        &self,
        caller: &Caller,
        subject: &str,
    ) -> Result<(), DocumentError> {
        if !valid_recipient(caller, subject) {
            return crate::rules::grant_admission(caller.subject.as_str(), subject, false, false);
        }
        let subject = SubjectId::new(subject);
        let erasing = match self.standing.as_deref() {
            Some(standing) => standing.authoritative(&subject).await?,
            None => false,
        };
        let directory = crate::rules::recipient_lookup(erasing, self.directory.as_deref())?;
        let registered = directory
            .exact_user(&subject)
            .await
            .map_err(directory_error)?
            .is_some();
        crate::rules::grant_admission(
            caller.subject.as_str(),
            subject.as_str(),
            erasing,
            registered,
        )
    }

    // formal: core — Pass the optional directory reference to the lookup gate. | rules::directory_port
    fn recipient_directory(&self) -> Result<&dyn DocumentRecipientDirectory, DocumentError> {
        crate::rules::directory_port(self.directory.as_deref())
    }
}

// formal: core — Supply subject spelling, byte length and exact self-match. | rules::recipient_text
fn valid_recipient(caller: &Caller, subject: &str) -> bool {
    crate::rules::recipient_text(subject, caller.subject.as_str())
}

// formal: no decision — Log the lookup failure and return the fixed directory-unavailable error.
fn directory_error(_: StoreError) -> DocumentError {
    tracing::warn!(target: "layer2_core::document_artifacts::recipients", "document share recipient lookup failed");
    DocumentError::RecipientDirectoryUnavailable
}
