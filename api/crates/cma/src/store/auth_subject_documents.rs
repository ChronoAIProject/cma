//! Shared encrypted subject decoding for point and joined identity reads.
use super::*;

impl MongoAuthStore {
    // formal: blocked — Read a single owner under the running verification lease before opening either envelope. | async, MongoDB | Decided by access_publication::publication. | store::account_erasure::race_tests::access::only_the_current_verification_lease_may_read_the_binding
    pub(super) async fn read_erasure_binding(
        &self,
        deletion: &layer2_core::account_deletion::AccountDeletion,
    ) -> Result<Option<cma_auth::AccessHandle>, StoreError> {
        use crate::store::account_deletions::RECORDS;
        use cma_auth::access_publication::{publication, Action, Observation};
        use futures_util::TryStreamExt;
        use mongodb::{bson::Bson, options::ReadConcern};

        let unavailable = || StoreError::Unavailable("cannot confirm erasure binding".into());
        let receipt = publication(Observation::Receipt {
            owner: deletion.subject.is_some(),
            lease: Some(deletion.work.lease.is_some()),
        });
        let (Action::Read { status, step }, Some(owner), Some(lease)) = (
            receipt,
            deletion.subject.as_ref(),
            deletion.work.lease.as_ref(),
        ) else {
            return Err(unavailable());
        };
        // One snapshot prevents an old worker from reading a new sign-in after
        // another worker completed its receipt and reopened this account.
        let db = self.client.database(&self.subjects.namespace().db);
        let pipeline = [
            doc! {"$match": {
                "_id":deletion.id.as_str(), "subject":owner.as_str(), "status":status,
                "step":step, "work.lease.token": &lease.token,
                "$expr": {"$gt":[{"$dateFromString":{"dateString":"$work.lease.expires_at"}}, "$$NOW"]}
            }},
            doc! {"$lookup": {
                "from":SUBJECTS, "localField":"subject", "foreignField":"_id",
                "pipeline":[{"$project":{"_id":1, "access_binding_id":1, "access_signing_key":1}}],
                "as":"subjects"
            }},
            doc! {"$project":{"_id":0,"subjects":1}},
        ];
        let selected = db
            .collection::<Document>(RECORDS)
            .aggregate(pipeline)
            .read_concern(ReadConcern::snapshot())
            .await
            .map_err(|_| unavailable())?
            .try_next()
            .await
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        let rows = selected.get_array("subjects").ok();
        let row = rows.and_then(|all| all.first()).and_then(Bson::as_document);
        let id = owner.as_str();
        let row = match publication(Observation::Selection {
            rows: rows.map(Vec::len),
            owner: id,
            stored: row.map(|doc| doc.get_str("_id").ok()),
            id: row.is_some_and(|doc| doc.contains_key("access_binding_id")),
            key: row.is_some_and(|doc| doc.contains_key("access_signing_key")),
        }) {
            Action::Done => return Ok(None),
            Action::InvalidOwner => {
                return Err(StoreError::Unavailable(
                    "cannot confirm binding owner".into(),
                ))
            }
            Action::Invalid => {
                return Err(StoreError::Malformed("invalid binding envelope".into()))
            }
            Action::Open => row.ok_or_else(unavailable)?,
            _ => return Err(unavailable()),
        };
        let open = |field: &str| {
            let malformed = || StoreError::Malformed("invalid binding envelope".into());
            let envelope =
                mongodb::bson::deserialize_from_bson(row.get(field).ok_or_else(malformed)?.clone())
                    .map_err(|_| malformed())?;
            self.cipher
                .open_for_erasure(SUBJECT_KIND, id.as_bytes(), field, envelope)
                .map(SecretValue::new)
        };
        Ok(Some(cma_auth::AccessHandle {
            binding_id: open("access_binding_id")?,
            signing_key: open("access_signing_key")?,
        }))
    }

    /// A damaged profile or binding must not hide a still-live inventory grant.
    /// Read the sealed bearer alone, without refreshing or rewriting the row.
    // formal: blocked — Confirm the owner and erasure before checking expiry and opening the inventory token. | async, MongoDB, SystemTime::now and decryption | Decided by cma_auth::rules::browser_expiry_is_live for the stored deadline. | store::auth::refresh_tests::mongo_access_handle_is_sealed_across_replicas_and_kept_on_browser_sign_in
    pub(in crate::store) async fn erasure_inventory_bearer(
        &self,
        owner: &SubjectId,
    ) -> Result<SecretValue, StoreError> {
        let unavailable = || StoreError::Unavailable("erasure inventory grant unavailable".into());
        let db = self.client.database(&self.subjects.namespace().db);
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| unavailable())?;
        let row = self
            .subjects
            .clone_with_type::<Document>()
            .find_one(doc! {
                "_id": owner.as_str(),
                "$expr": { "$and": [
                    { "$eq": ["$document_schema_version", DOCUMENT_SCHEMA_VERSION] },
                    { "$eq": [{ "$type": "$refresh_lease" }, "null"] },
                ] },
            })
            .projection(doc! { "_id":1, "access_token":1, "token_expires_at":1 })
            .session(&mut session)
            .await
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        if row.get_str("_id").ok() != Some(owner.as_str())
            || !crate::store::account_deletions::erasing_in_session(&db, owner, &mut session)
                .await
                .map_err(|_| unavailable())?
            || !cma_auth::rules::browser_expiry_is_live(
                row.get_datetime("token_expires_at")
                    .map_err(|_| unavailable())?
                    .to_system_time()
                    .duration_since(SystemTime::now())
                    .ok()
                    .map(|remaining| remaining.as_nanos()),
            )
        {
            return Err(unavailable());
        }
        let sealed = mongodb::bson::deserialize_from_bson(
            row.get("access_token").ok_or_else(unavailable)?.clone(),
        )
        .map_err(|_| unavailable())?;
        let token = SecretValue::new(self.cipher.open_for_erasure(
            SUBJECT_KIND,
            owner.as_str().as_bytes(),
            "access_token",
            sealed,
        )?);
        if token.expose().is_empty() || !token.expose().bytes().all(|b| b.is_ascii_graphic()) {
            return Err(unavailable());
        }
        Ok(token)
    }

    pub(super) fn subject_to_doc(&self, state: SubjectAuthState) -> Result<SubjectDoc, StoreError> {
        state.validate()?;
        let id = state.subject.as_str().as_bytes();
        let (access_token, refresh_token, token_expires_at) = match state.tokens {
            Some(tokens) => (
                Some(self.cipher.seal(
                    SUBJECT_KIND,
                    id,
                    "access_token",
                    tokens.access_token.expose(),
                )?),
                tokens
                    .refresh_token
                    .as_ref()
                    .map(|token| {
                        self.cipher
                            .seal(SUBJECT_KIND, id, "refresh_token", token.expose())
                    })
                    .transpose()?,
                Some(DateTime::from_system_time(tokens.expires_at)),
            ),
            None => (None, None, None),
        };
        let (access_binding_id, access_signing_key) = match state.access_handle {
            Some(handle) => (
                Some(self.cipher.seal(
                    SUBJECT_KIND,
                    id,
                    "access_binding_id",
                    handle.binding_id.expose(),
                )?),
                Some(self.cipher.seal(
                    SUBJECT_KIND,
                    id,
                    "access_signing_key",
                    handle.signing_key.expose(),
                )?),
            ),
            None => (None, None),
        };
        Ok(SubjectDoc {
            subject: state.subject.0,
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
            incarnation: state.incarnation,
            revision: state.revision,
            token_generation: state.token_generation,
            refresh_lease: state.refresh_lease.map(|lease| RefreshLeaseDoc {
                holder: lease.holder,
                expires_at: DateTime::from_system_time(lease.expires_at),
            }),
            authorization: state.authorization,
            profile: state.profile,
            access_token,
            refresh_token,
            token_expires_at,
            access_binding_id,
            access_signing_key,
        })
    }

    pub(super) fn subject_from_document(
        &self,
        document: Document,
    ) -> Result<SubjectAuthState, StoreError> {
        let document = mongodb::bson::deserialize_from_document(document)
            .map_err(|_| StoreError::Malformed("subject auth document is invalid".into()))?;
        self.subject_from_doc(document)
    }

    pub(super) fn subject_from_doc(
        &self,
        document: SubjectDoc,
    ) -> Result<SubjectAuthState, StoreError> {
        schema::require_current(document.document_schema_version)?;
        let id = document.subject.as_bytes();
        let tokens = match (
            document.access_token,
            document.refresh_token,
            document.token_expires_at,
        ) {
            (Some(access), refresh_token, Some(expires_at)) => Some(DurableSubjectTokens {
                access_token: SecretValue::new(self.cipher.open(
                    SUBJECT_KIND,
                    id,
                    "access_token",
                    access,
                )?),
                refresh_token: refresh_token
                    .map(|refresh| self.cipher.open(SUBJECT_KIND, id, "refresh_token", refresh))
                    .transpose()?
                    .map(SecretValue::new),
                expires_at: expires_at.to_system_time(),
            }),
            (None, None, None) => None,
            _ => {
                return Err(StoreError::Malformed(
                    "subject auth token fields are incomplete".into(),
                ))
            }
        };
        let access_handle = match (document.access_binding_id, document.access_signing_key) {
            (Some(binding), Some(key)) if tokens.is_some() => Some(cma_auth::AccessHandle {
                binding_id: SecretValue::new(self.cipher.open(
                    SUBJECT_KIND,
                    id,
                    "access_binding_id",
                    binding,
                )?),
                signing_key: SecretValue::new(self.cipher.open(
                    SUBJECT_KIND,
                    id,
                    "access_signing_key",
                    key,
                )?),
            }),
            (None, None) => None,
            _ => {
                return Err(StoreError::Malformed(
                    "subject access handle is incomplete".into(),
                ))
            }
        };
        let state = SubjectAuthState {
            subject: SubjectId::new(document.subject),
            incarnation: document.incarnation,
            revision: document.revision,
            token_generation: document.token_generation,
            refresh_lease: document.refresh_lease.map(|lease| SubjectRefreshLease {
                holder: lease.holder,
                expires_at: lease.expires_at.to_system_time(),
            }),
            authorization: document.authorization,
            profile: document.profile,
            tokens,
            access_handle,
        };
        state.validate()?;
        Ok(state)
    }
}
