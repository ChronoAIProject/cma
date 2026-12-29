use super::{service::*, *};
pub(super) use crate::rules::Command;
use crate::Caller;

impl DocumentService {
    // formal: blocked — The mutate future reaches DocumentStore through mutate_guarded. Its entry point validates write size, title and Markdown before suspension.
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
    // formal: no decision — Forward the supplied subject and payload as Grant and return its document.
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
    // formal: blocked — The mutate future reaches DocumentStore through mutate_guarded. subject_text checks the supplied subject before that call.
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
    // formal: blocked — The mutate future reaches DocumentStore through mutate_guarded. digest_bytes checks the actual token before that call.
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
    // formal: blocked — The mutate future reaches DocumentStore through mutate_guarded. id_bytes checks the actual link identifier before that call.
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
    // formal: blocked — The mutate future reaches DocumentStore through mutate_guarded. checked_comment checks the original body before that call.
    pub async fn comment(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        key: &str,
        body: CreateDocumentComment,
    ) -> Result<DocumentMutation, DocumentError> {
        if !crate::rules::checked_comment(&body.body) {
            return Err(DocumentError::Invalid);
        }
        self.mutate(caller, id, token, key, Command::Comment(body))
            .await
    }
    // formal: blocked — The mutate future reaches DocumentStore through mutate_guarded. id_bytes checks the actual comment identifier before that call.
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
    // formal: blocked — DocumentStore compare_exchange variants return the atomic outcome, RuntimeGuard::validate rechecks attribution, and BTreeMap::get and insert bind keyed receipts. mutation_policy, replay_outcome, next_revision, and commit_target cover the pure policy. The async retry and receipt insertion order remain open.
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
        let policy = crate::rules::mutation_policy(&command);
        let receipt_key = types::fingerprint(&(caller.subject.as_str(), policy.operation, key))?;
        let fingerprint = types::fingerprint(&command)?;
        for _ in 0..4 {
            let mut record = if policy.owner_only {
                self.owner(caller, id).await?
            } else {
                self.authorize(caller, id, token, true).await?
            };
            if let Some(guard) = guard {
                guard.validate(Some(&record)).await?;
            }
            if let Some(receipt) = record.receipts.get(&receipt_key) {
                crate::rules::replay_fingerprint(&receipt.fingerprint, &fingerprint)?;
                return crate::rules::replay_outcome(
                    receipt.outcome.clone(),
                    access(caller, token, &record),
                );
            }
            if let Command::Grant(subject, _) = &command {
                // A replay never depends on the recipient's current registration.
                self.require_share_recipient(caller, subject).await?;
            }
            let previous = record.metadata.revision;
            record.metadata.revision = crate::rules::next_revision(
                record.receipts.len(),
                self.revocation_reserve_enabled,
                policy.revokes_access,
                previous,
                policy.expected,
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
            self.validate_write(&record, policy.revokes_access)?;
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
    // formal: blocked — DocumentService::upload awaits the quota and object ports, and UUID v5 produces the link and comment IDs. store_grant and revoke_grants prove exact grant edits. Link, comment and immutable revision frames remain open.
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
                crate::rules::store_grant(&mut record.shares, subject.clone(), body.permission)?;
            }
            Command::Revoke(subject, _) => {
                crate::rules::revoke_grants(&mut record.shares, subject)?;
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
                    crate::rules::select_revision(
                        &record.revisions,
                        Some(candidate),
                        record.metadata.source_revision,
                    )
                    .is_ok(),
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
