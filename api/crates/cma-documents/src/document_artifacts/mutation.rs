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
    // formal: blocked — DocumentStore compare_exchange variants return the atomic outcome, RuntimeGuard::validate rechecks attribution, and BTreeMap::get and insert bind keyed receipts. edit_action requires the first guard before replay or fresh recipient admission. edit_commit checks the final guard and CAS destination. mutation_outcome limits retries to lost compare-exchange. receipt_write binds the inserted operation key, command fingerprint and authorized outcome. The BTreeMap insertion and async driver calls remain outside Verus.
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
        for attempt in 0..4 {
            let mut record = if policy.owner_only {
                self.owner(caller, id).await?
            } else {
                self.authorize(caller, id, token, true).await?
            };
            let checked = match guard {
                Some(guard) => guard.validate(Some(&record)).await,
                None => Ok(()),
            };
            let receipt = record.receipts.get(&receipt_key);
            let action = crate::rules::edit_action(
                &command,
                checked,
                receipt.map(|row| row.fingerprint.as_str()),
                &fingerprint,
            )?;
            match action {
                crate::rules::EditAction::Replay => {
                    let stored = receipt.ok_or(DocumentError::Corrupt)?;
                    return crate::rules::replay_outcome(
                        stored.outcome.clone(),
                        access(caller, token, &record),
                    );
                }
                crate::rules::EditAction::CheckRecipient(subject) => {
                    self.require_share_recipient(caller, subject).await?;
                }
                crate::rules::EditAction::Apply => {}
            }
            let previous = record.metadata.revision;
            record.metadata.revision = crate::rules::edit_revision(
                &command,
                previous,
                record.receipts.len(),
                self.revocation_reserve_enabled,
            )?;
            record.metadata.updated_at = crate::now_rfc3339();
            let (mut outcome, source) = self.apply(caller, key, &command, &mut record).await?;
            outcome.document = view(caller, token, &record)?;
            let (key, receipt) = crate::rules::receipt_write(
                receipt_key.clone(),
                fingerprint.clone(),
                outcome.clone(),
            );
            record.receipts.insert(key, receipt);
            // Ordinary mutations cannot consume the reserved count or bytes.
            // Revocation removes a live grant/link before recording its receipt;
            // it never evicts a receipt that could otherwise replay an old grant.
            self.validate_write(&record, policy.revokes_access)?;
            // This single aggregate CAS fences all concurrent revocations and
            // comment admission. Retry reloads policy before producing effects.
            let checked = match guard {
                Some(guard) => guard.validate(Some(&record)).await,
                None => Ok(()),
            };
            use crate::rules::CommitTarget;
            let (target, recipient) =
                crate::rules::edit_commit(&command, checked, source.is_some())?;
            let stored = match target {
                CommitTarget::Recipient => {
                    self.store
                        .compare_exchange_grant(
                            previous,
                            &record,
                            recipient.ok_or(DocumentError::Corrupt)?,
                        )
                        .await
                }
                CommitTarget::Source => {
                    self.store
                        .compare_exchange_source(
                            previous,
                            &record,
                            source.as_ref().ok_or(DocumentError::Corrupt)?,
                            &receipt_key,
                        )
                        .await
                }
                CommitTarget::Metadata => self.store.compare_exchange(previous, &record).await,
            };
            if let Some(applied) = crate::rules::mutation_outcome(attempt, stored, outcome)? {
                return Ok(applied);
            }
        }
        Err(DocumentError::Conflict)
    }
    // formal: blocked — DocumentService::upload awaits the quota and object ports, and UUID v5 produces the link and comment IDs. store_grant and revoke_grants prove exact grant edits. store_link, store_comment and record_revision fix the append frame. revoke_links and erase_comments prove ordered retention and the refusal frame. str::to_lowercase supplies the search title, and update_title applies both title fields. prior_source_key and edit_source bind the exact retained or uploaded source; mutation_payload selects the returned link or comment from the command.
    async fn apply(
        &self,
        caller: &Caller,
        key: &str,
        command: &Command,
        record: &mut StoredDocument,
    ) -> Result<(DocumentMutation, Option<DocumentSourceWrite>), DocumentError> {
        let mut link = None;
        let mut source = None;
        match command {
            Command::Update(body) => {
                crate::rules::append_revision(record.revisions.len())?;
                let previous = crate::rules::prior_source_key(&record.revisions)?.to_owned();
                if let Some(markdown) = &body.markdown {
                    source = Some(
                        self.upload(
                            &record.metadata.owner_subject,
                            &record.metadata.id,
                            markdown.as_bytes(),
                        )
                        .await?,
                    );
                }
                let object = crate::rules::edit_source(
                    &mut record.metadata,
                    previous,
                    source.as_ref().map(|write| {
                        (
                            write.source.object_key(),
                            write.source.sha256.clone(),
                            write.source.bytes,
                        )
                    }),
                );
                let lowercase = body
                    .title
                    .as_deref()
                    .map(str::to_lowercase)
                    .unwrap_or_default();
                crate::rules::update_title(
                    body,
                    lowercase,
                    &mut record.metadata.title,
                    &mut record.title_search,
                );
                crate::rules::record_revision(
                    &mut record.revisions,
                    &mut record.metadata,
                    object,
                    caller.subject.to_string(),
                )?;
            }
            Command::Grant(subject, body) => {
                crate::rules::store_grant(&mut record.shares, subject.clone(), body.permission)?;
            }
            Command::Revoke(subject, _) => {
                crate::rules::revoke_grants(&mut record.shares, subject)?;
            }
            Command::Link(body) => {
                let token_sha256 = digest(body.token.as_bytes());
                let metadata = DocumentLink {
                    id: types::identity("dln_", &[&record.metadata.id, key]),
                    permission: body.permission,
                    created_at: record.metadata.updated_at.clone(),
                };
                crate::rules::store_link(&mut record.links, token_sha256, metadata.clone())?;
                link = Some(metadata);
            }
            Command::RevokeLink(id, _) => {
                crate::rules::revoke_links(&mut record.links, id)?;
            }
            Command::Comment(body) => {
                let value = DocumentComment {
                    id: types::identity(
                        "dcm_",
                        &[&record.metadata.id, caller.subject.as_str(), key],
                    ),
                    author_subject: caller.subject.to_string(),
                    body: body.body.clone(),
                    document_revision: 0,
                    created_at: record.metadata.updated_at.clone(),
                };
                crate::rules::store_comment(
                    &mut record.comments,
                    &record.revisions,
                    body.document_revision,
                    record.metadata.source_revision,
                    value,
                )?;
            }
            Command::RemoveComment(id, _) => {
                crate::rules::erase_comments(
                    &mut record.comments,
                    id,
                    &record.metadata.owner_subject,
                    caller.subject.as_str(),
                )?;
            }
        }
        Ok((
            crate::rules::mutation_payload(
                command,
                record.metadata.clone(),
                &record.comments,
                link,
            ),
            source,
        ))
    }
}
