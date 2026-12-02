use super::{
    types::valid_subject, DocumentError, DocumentService, DocumentShareRecipient, DocumentShareView,
};
use crate::{Caller, PublicIdentity, StoreError, SubjectId, UserDirectory};
use futures_util::{stream, StreamExt};
use std::{collections::BTreeMap, sync::Arc};

impl From<PublicIdentity> for DocumentShareRecipient {
    fn from(identity: PublicIdentity) -> Self {
        Self {
            subject: identity.subject,
            display_name: identity.display_name,
        }
    }
}

impl DocumentService {
    pub fn with_directory(mut self: Arc<Self>, directory: Arc<UserDirectory>) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("document directory is configured before sharing")
            .directory = Some(directory);
        self
    }

    pub async fn shares(
        &self,
        caller: &Caller,
        id: &str,
    ) -> Result<Vec<DocumentShareView>, DocumentError> {
        let record = self.owner(caller, id).await?;
        let (shares, mut names) = match &self.directory {
            Some(directory) if !record.shares.is_empty() => {
                let subjects: Vec<_> = record
                    .shares
                    .iter()
                    .map(|share| SubjectId::new(&share.subject))
                    .collect();
                let names = self.share_display_names(directory, &subjects).await;
                // The directory read must not publish a grant removed while it was pending.
                (self.owner(caller, id).await?.shares, names)
            }
            _ => (record.shares, BTreeMap::new()),
        };
        Ok(shares
            .into_iter()
            .map(|grant| DocumentShareView {
                display_name: names.remove(&grant.subject),
                grant,
            })
            .collect())
    }

    async fn share_display_names(
        &self,
        directory: &UserDirectory,
        subjects: &[SubjectId],
    ) -> BTreeMap<String, String> {
        let names = match directory.display_names(subjects).await {
            Ok(names) => names,
            Err(_) => {
                tracing::warn!("document share inventory directory unavailable");
                // The owner still needs the grant inventory to remove access.
                return BTreeMap::new();
            }
        };
        stream::iter(names)
            .map(|(subject, name)| async move {
                let name = name.trim();
                if name.len() > 256 || name.chars().any(char::is_control) {
                    return None;
                }
                match self.standing.authoritative(&SubjectId::new(&subject)).await {
                    Ok(false) => Some((subject, name.to_owned())),
                    Ok(true) => None,
                    Err(_) => {
                        tracing::warn!("document share recipient standing unavailable");
                        None
                    }
                }
            })
            .buffer_unordered(8)
            .filter_map(std::future::ready)
            .collect()
            .await
    }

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
                let erasing = self
                    .standing
                    .authoritative(&subject)
                    .await
                    .map_err(|_| DocumentError::Unavailable)?;
                return Ok(if erasing {
                    Vec::new()
                } else {
                    vec![user.identity.into()]
                });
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
            if !self
                .standing
                .erasing(&person.subject)
                .await
                .map_err(|_| DocumentError::Unavailable)?
            {
                recipients.push(person.into());
            }
        }
        Ok(recipients)
    }

    pub(super) async fn require_share_recipient(
        &self,
        caller: &Caller,
        subject: &str,
    ) -> Result<(), DocumentError> {
        if !valid_recipient(caller, subject) {
            return Err(DocumentError::InvalidShareRecipient);
        }
        let subject = SubjectId::new(subject);
        if self
            .standing
            .authoritative(&subject)
            .await
            .map_err(|_| DocumentError::Unavailable)?
            || self
                .recipient_directory()?
                .exact_user(&subject)
                .await
                .map_err(directory_error)?
                .is_none()
        {
            return Err(DocumentError::ShareRecipientUnavailable);
        }
        Ok(())
    }

    fn recipient_directory(&self) -> Result<&UserDirectory, DocumentError> {
        self.directory
            .as_deref()
            .ok_or(DocumentError::RecipientDirectoryUnavailable)
    }
}

fn valid_recipient(caller: &Caller, subject: &str) -> bool {
    valid_subject(subject)
        && subject.is_ascii()
        && subject.trim() == subject
        && subject != caller.subject.as_str()
}

fn directory_error(_: StoreError) -> DocumentError {
    tracing::warn!("document share recipient lookup failed");
    DocumentError::RecipientDirectoryUnavailable
}
