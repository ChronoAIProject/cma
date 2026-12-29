use super::{service::*, *};
use crate::Caller;
use serde::Serialize;

#[derive(Serialize)]
pub(super) enum Command {
    Update(UpdateDocument),
    Grant(String, GrantDocument),
    Revoke(String, u64),
    Link(CreateDocumentLink),
    RevokeLink(String, u64),
    Comment(CreateDocumentComment),
    RemoveComment(String, u64),
}
impl Command {
    // formal: blocked — Select the command revision, leaving new comments unversioned.
    fn expected(&self) -> Option<u64> {
        match self {
            Self::Update(v) => Some(v.expected_revision),
            Self::Grant(_, v) => Some(v.expected_revision),
            Self::Link(v) => Some(v.expected_revision),
            Self::Revoke(_, v) | Self::RevokeLink(_, v) | Self::RemoveComment(_, v) => Some(*v),
            Self::Comment(_) => None,
        }
    }
    // formal: blocked — Require owner authority for commands other than comment operations.
    fn owner_only(&self) -> bool {
        !matches!(self, Self::Comment(_) | Self::RemoveComment(_, _))
    }
    // formal: blocked — Restrict the receipt reserve to grant and link revocations.
    fn revokes_access(&self) -> bool {
        matches!(self, Self::Revoke(..) | Self::RevokeLink(..))
    }
    // formal: blocked — Preserve the command tag used in the durable receipt key.
    fn operation(&self) -> &'static str {
        match self {
            Self::Update(_) => "update",
            Self::Grant(..) => "grant",
            Self::Revoke(..) => "revoke",
            Self::Link(_) => "link",
            Self::RevokeLink(..) => "revoke_link",
            Self::Comment(_) => "comment",
            Self::RemoveComment(..) => "remove_comment",
        }
    }
}
impl DocumentService {
    // formal: blocked — Validate changes before admitting a revision.
    pub async fn update(
        &self,
        caller: &Caller,
        id: &str,
        key: &str,
        body: UpdateDocument,
    ) -> Result<DocumentView, DocumentError> {
        crate::rules::owner_write(
            body.markdown.as_ref().map_or(0, String::len),
            crate::rules::valid_update(
                body.title.as_deref().map(types::valid_title),
                body.markdown.as_deref().map(types::valid_markdown),
            ),
        )?;
        Ok(self
            .mutate(caller, id, None, key, Command::Update(body))
            .await?
            .document)
    }
    // formal: blocked — Apply a recipient grant against the expected revision.
    pub async fn grant(
        &self,
        caller: &Caller,
        id: &str,
        key: &str,
        subject: &str,
        body: GrantDocument,
    ) -> Result<DocumentView, DocumentError> {
        Ok(self
            .mutate(caller, id, None, key, Command::Grant(subject.into(), body))
            .await?
            .document)
    }
    // formal: blocked — Reject an invalid subject before applying a grant revocation.
    pub async fn revoke(
        &self,
        caller: &Caller,
        id: &str,
        key: &str,
        subject: &str,
        expected_revision: u64,
    ) -> Result<DocumentView, DocumentError> {
        if !types::valid_subject(subject) {
            return Err(DocumentError::Invalid);
        }
        Ok(self
            .mutate(
                caller,
                id,
                None,
                key,
                Command::Revoke(subject.into(), expected_revision),
            )
            .await?
            .document)
    }
    // formal: blocked — Validate the link token before changing policy.
    pub async fn create_link(
        &self,
        caller: &Caller,
        id: &str,
        key: &str,
        body: CreateDocumentLink,
    ) -> Result<DocumentMutation, DocumentError> {
        if !valid_token(&body.token) {
            return Err(DocumentError::Invalid);
        }
        self.mutate(caller, id, None, key, Command::Link(body))
            .await
    }
    // formal: blocked — Validate the link identifier before revocation.
    pub async fn revoke_link(
        &self,
        caller: &Caller,
        id: &str,
        key: &str,
        link: &str,
        expected_revision: u64,
    ) -> Result<DocumentView, DocumentError> {
        if !valid_id(link, "dln_") {
            return Err(DocumentError::Invalid);
        }
        Ok(self
            .mutate(
                caller,
                id,
                None,
                key,
                Command::RevokeLink(link.into(), expected_revision),
            )
            .await?
            .document)
    }
    // formal: blocked — Validate the body before admitting the comment.
    pub async fn comment(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        key: &str,
        body: CreateDocumentComment,
    ) -> Result<DocumentMutation, DocumentError> {
        if !crate::rules::valid_comment(
            body.body.len(),
            !body.body.trim().is_empty(),
            body.body.contains('\0'),
        ) {
            return Err(DocumentError::Invalid);
        }
        self.mutate(caller, id, token, key, Command::Comment(body))
            .await
    }
    // formal: blocked — Validate the identifier before removing the comment.
    pub async fn remove_comment(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        key: &str,
        comment: &str,
        expected_revision: u64,
    ) -> Result<DocumentView, DocumentError> {
        if !valid_id(comment, "dcm_") {
            return Err(DocumentError::Invalid);
        }
        Ok(self
            .mutate(
                caller,
                id,
                token,
                key,
                Command::RemoveComment(comment.into(), expected_revision),
            )
            .await?
            .document)
    }
    // formal: no decision — Forward the command without a runtime guard.
    async fn mutate(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        key: &str,
        command: Command,
    ) -> Result<DocumentMutation, DocumentError> {
        self.mutate_guarded(caller, id, token, key, command, None)
            .await
    }
    // formal: blocked — Recheck authority, resolve replay, apply one revision and retry only after a lost compare-exchange.
    pub(super) async fn mutate_guarded(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        key: &str,
        command: Command,
        guard: Option<&dyn super::runtime::RuntimeGuard>,
    ) -> Result<DocumentMutation, DocumentError> {
        principal(caller)?;
        operation_key(key)?;
        let receipt_key = types::fingerprint(&(caller.subject.as_str(), command.operation(), key))?;
        let fingerprint = types::fingerprint(&command)?;
        for _ in 0..4 {
            let mut record = if command.owner_only() {
                self.owner(caller, id).await?
            } else {
                self.authorize(caller, id, token, true).await?
            };
            if let Some(guard) = guard {
                guard.validate(Some(&record)).await?;
            }
            if let Some(receipt) = record.receipts.get(&receipt_key) {
                crate::rules::mutation_replay(receipt.fingerprint == fingerprint)?;
                let mut outcome = receipt.outcome.clone();
                outcome.document.access = access(caller, token, &record)?;
                return Ok(outcome);
            }
            if let Command::Grant(subject, _) = &command {
                // A replay never depends on the recipient's current registration.
                self.require_share_recipient(caller, subject).await?;
            }
            let previous = record.metadata.revision;
            record.metadata.revision = crate::rules::next_revision(
                record.receipts.len(),
                self.revocation_reserve_enabled,
                command.revokes_access(),
                previous,
                command.expected(),
            )?;
            record.metadata.updated_at = crate::now_rfc3339();
            let (mut outcome, source) = self.apply(caller, key, &command, &mut record).await?;
            outcome.document = view(caller, token, &record)?;
            record.receipts.insert(
                receipt_key.clone(),
                DocumentReceipt {
                    fingerprint: fingerprint.clone(),
                    outcome: outcome.clone(),
                },
            );
            // Ordinary mutations cannot consume the reserved count or bytes.
            // Revocation removes a live grant/link before recording its receipt;
            // it never evicts a receipt that could otherwise replay an old grant.
            self.validate_write(&record, command.revokes_access())?;
            // This single aggregate CAS fences all concurrent revocations and
            // comment admission. Retry reloads policy before producing effects.
            if let Some(guard) = guard {
                guard.validate(Some(&record)).await?;
            }
            use crate::rules::CommitTarget;
            let recipient = match &command {
                Command::Grant(subject, _) => Some(subject.as_str()),
                _ => None,
            };
            let stored = match crate::rules::commit_target(recipient.is_some(), source.is_some()) {
                CommitTarget::Recipient => {
                    self.store
                        .compare_exchange_grant(
                            previous,
                            &record,
                            recipient.ok_or(DocumentError::Corrupt)?,
                        )
                        .await?
                }
                CommitTarget::Source => {
                    self.store
                        .compare_exchange_source(
                            previous,
                            &record,
                            source.as_ref().ok_or(DocumentError::Corrupt)?,
                            &receipt_key,
                        )
                        .await?
                }
                CommitTarget::Metadata => self.store.compare_exchange(previous, &record).await?,
            };
            if stored {
                return Ok(outcome);
            }
        }
        Err(DocumentError::Conflict)
    }
    // formal: blocked — Apply the selected command to the aggregate and return the corresponding receipt and optional source.
    async fn apply(
        &self,
        caller: &Caller,
        key: &str,
        command: &Command,
        record: &mut StoredDocument,
    ) -> Result<(DocumentMutation, Option<DocumentSourceWrite>), DocumentError> {
        let mut comment = None;
        let mut link = None;
        let mut source = None;
        match command {
            Command::Update(body) => {
                crate::rules::append_revision(record.revisions.len())?;
                let last = record.revisions.last().ok_or(DocumentError::Corrupt)?;
                let mut object = last.object_key.clone();
                if let Some(markdown) = &body.markdown {
                    let uploaded = self
                        .upload(
                            &record.metadata.owner_subject,
                            &record.metadata.id,
                            markdown.as_bytes(),
                        )
                        .await?;
                    object = uploaded.source.object_key();
                    record.metadata.sha256 = uploaded.source.sha256.clone();
                    record.metadata.size_bytes = uploaded.source.bytes;
                    source = Some(uploaded);
                }
                if let Some(title) = &body.title {
                    record.metadata.title = title.clone();
                    record.title_search = title.to_lowercase();
                }
                record.metadata.source_revision = record.metadata.revision;
                record.revisions.push(StoredRevision {
                    object_key: object,
                    metadata: DocumentRevision {
                        revision: record.metadata.revision,
                        title: record.metadata.title.clone(),
                        sha256: record.metadata.sha256.clone(),
                        size_bytes: record.metadata.size_bytes,
                        created_at: record.metadata.updated_at.clone(),
                        author_subject: caller.subject.to_string(),
                    },
                });
            }
            Command::Grant(subject, body) => {
                let count = record.shares.len();
                let existing = record.shares.iter_mut().find(|s| &s.subject == subject);
                crate::rules::grant(count, existing.is_some())?;
                if let Some(share) = existing {
                    share.permission = body.permission;
                } else {
                    record.shares.push(DocumentShare {
                        subject: subject.clone(),
                        permission: body.permission,
                    });
                }
            }
            Command::Revoke(subject, _) => {
                crate::rules::revocation(record.shares.iter().any(|s| &s.subject == subject))?;
                record.shares.retain(|s| &s.subject != subject);
            }
            Command::Link(body) => {
                let token_sha256 = digest(body.token.as_bytes());
                crate::rules::add_link(
                    record.links.len(),
                    record.links.iter().any(|l| l.token_sha256 == token_sha256),
                )?;
                let metadata = DocumentLink {
                    id: types::identity("dln_", &[&record.metadata.id, key]),
                    permission: body.permission,
                    created_at: record.metadata.updated_at.clone(),
                };
                link = Some(metadata.clone());
                record.links.push(StoredLink {
                    metadata,
                    token_sha256,
                });
            }
            Command::RevokeLink(id, _) => {
                crate::rules::revocation(record.links.iter().any(|l| &l.metadata.id == id))?;
                record.links.retain(|l| &l.metadata.id != id);
            }
            Command::Comment(body) => {
                let candidate = body
                    .document_revision
                    .unwrap_or(record.metadata.source_revision);
                let revision = crate::rules::comment_target(
                    record.comments.len(),
                    body.document_revision,
                    record.metadata.source_revision,
                    record
                        .revisions
                        .iter()
                        .any(|r| r.metadata.revision == candidate),
                )?;
                let value = DocumentComment {
                    id: types::identity(
                        "dcm_",
                        &[&record.metadata.id, caller.subject.as_str(), key],
                    ),
                    author_subject: caller.subject.to_string(),
                    body: body.body.clone(),
                    document_revision: revision,
                    created_at: record.metadata.updated_at.clone(),
                };
                comment = Some(value.clone());
                record.comments.push(value);
            }
            Command::RemoveComment(id, _) => {
                let value = record
                    .comments
                    .iter()
                    .find(|c| &c.id == id)
                    .ok_or(DocumentError::NotFound)?;
                crate::rules::may_remove_comment(
                    record.metadata.owner_subject == caller.subject.as_str(),
                    value.author_subject == caller.subject.as_str(),
                )?;
                record.comments.retain(|c| &c.id != id);
            }
        }
        Ok((
            DocumentMutation {
                document: record.metadata.clone(),
                comment,
                link,
            },
            source,
        ))
    }
}
