//! The credential that a person supplied for a binding. It changes only inside one transaction that
//! also fences the binding, so no caller can keep, replace or remove it on its own.

use cma_kit_mongo::guarded::TransitionOutcome;
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::binding::ProviderBinding;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::{CoreError, SandboxId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::{Client, ClientSession, Collection};

use crate::binding_credentials::{BindingCredentialError, BindingCredentials, SuppliedVault};
use crate::binding_version::integer;
use crate::guarded::side_write_with_generation;
use crate::transaction_terminal::guarded::GuardedTerminal as _;
use crate::transaction_terminal::publication::{commit_transaction, start_transaction};
use rules::{
    binding_commit_confirmed, binding_fence, binding_sandbox_removed, rotation_generation,
    rotation_written, BindingFence, RemovedSandbox, RotatedSandbox, RotationGeneration,
};

#[doc(hidden)]
pub mod rules;

/// A refusal, or the driver error that a caller may answer with another attempt.
#[derive(Debug)]
pub enum BindingTransactionError {
    Domain(CoreError),
    Driver(mongodb::error::Error),
}

impl BindingTransactionError {
    // formal: no decision — Keep a refusal and let the caller name a driver error.
    pub fn into_core(
        self,
        unavailable: impl FnOnce(mongodb::error::Error) -> CoreError,
    ) -> CoreError {
        match self {
            Self::Domain(error) => error,
            Self::Driver(error) => unavailable(error),
        }
    }
}

impl From<CoreError> for BindingTransactionError {
    // formal: no decision — Keep the original refusal.
    fn from(error: CoreError) -> Self {
        Self::Domain(error)
    }
}

/// How the rows of a binding and its Sandbox are read and written. The crates above own both forms.
#[derive(Clone, Copy)]
pub struct BindingRows {
    pub version: i64,
    pub read: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    pub write: fn(&ProviderBinding) -> Result<Document, SandboxStoreError>,
    pub sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
}

/// The store of the credentials that people supplied for bindings.
pub struct BindingCustody<'a, V: SuppliedVault> {
    pub client: &'a Client,
    pub bindings: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub credentials: BindingCredentials<'a, V>,
    pub rows: BindingRows,
}

impl<V: SuppliedVault> BindingCustody<'_, V> {
    /// Keep the credential of a binding that waits for it. The caller builds it after the fence.
    // formal: no decision — Run the steps on one session. The first refusal aborts them.
    pub async fn retain(
        &self,
        binding: &ProviderBinding,
        credential: impl FnOnce() -> Result<V::Opened, CoreError> + Send,
    ) -> Result<(), CoreError> {
        let mut session = self.open().await.map_err(custody_unavailable)?;
        let kept = async {
            self.fence(&mut session, binding).await?;
            let credential = credential()?;
            let credentials = &self.credentials;
            let kept = credentials.retain(&mut session, &credential).await;
            kept.map_err(credential_refused)
        }
        .await;
        if let Err(error) = kept {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
        commit(&mut session).await.map_err(custody_unavailable)
    }

    /// Remove the credentials of a Sandbox that the binding has given up.
    // formal: no decision — Run the steps on one session. The first refusal aborts them.
    pub async fn remove(&self, binding: &ProviderBinding, id: &SandboxId) -> Result<(), CoreError> {
        let mut session = self.open().await.map_err(custody_unavailable)?;
        if let Err(error) = self.remove_fenced(&mut session, binding, id).await {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
        commit(&mut session).await.map_err(custody_unavailable)
    }

    // formal: core — Remove only after the fence, and only when no Sandbox of the binding still uses a credential. | Layer 2 binding | ProviderBinding::require_credential_retirement decides whether the binding has given the Sandbox up. | binding_custody::rules::binding_sandbox_removed
    async fn remove_fenced(
        &self,
        session: &mut ClientSession,
        binding: &ProviderBinding,
        id: &SandboxId,
    ) -> Result<(), CoreError> {
        self.fence(session, binding).await?;
        binding.require_credential_retirement(id)?;
        let row = self
            .sandboxes
            .find_one(doc! {"_id": id.as_str()})
            .session(&mut *session)
            .await
            .map_err(custody_unavailable)?;
        let sandbox = row
            .map(|row| (self.rows.sandbox)(&row))
            .transpose()
            .map_err(custody_unavailable)?;
        if !binding_sandbox_removed(sandbox.as_ref().map(|sandbox| RemovedSandbox {
            sandboxes: (sandbox.id.as_str(), id.as_str()),
            owners: (sandbox.owner.as_str(), binding.owner.as_str()),
            status: sandbox.status,
        })) {
            return Err(invalid("binding sandbox has not retired"));
        }
        let credentials = &self.credentials;
        let removed = credentials.forget(session, id, &binding.owner).await;
        removed.map_err(credential_refused)
    }

    /// Replace the credential of a binding, its Sandbox and its record together. The caller builds
    /// the credential for the next binding and the generation that this store names. Record usage
    /// on this transaction after retaining the credential and before saving the binding.
    // formal: no decision — Ask the binding for its successor and run the steps on one session. The first refusal aborts them.
    pub async fn rotate<U: Sync, E>(
        &self,
        binding: &ProviderBinding,
        key_sha256: String,
        credential: impl FnOnce(&ProviderBinding, Option<u64>) -> Result<Option<V::Opened>, CoreError>
            + Send,
        usage: &U,
        record_saved: for<'a> fn(
            &'a U,
            &'a mut ClientSession,
            &'a Sandbox,
            u64,
        ) -> BoxFuture<'a, Result<(), E>>,
    ) -> Result<ProviderBinding, CoreError> {
        let next = binding.rotate_credential(key_sha256, layer2_core::now_rfc3339())?;
        let mut session = self.open().await.map_err(rotation_unavailable)?;
        let rotated = self
            .rotate_fenced(
                &mut session,
                binding,
                &next,
                credential,
                usage,
                record_saved,
            )
            .await;
        if let Err(error) = rotated {
            if session.abort_guarded().await.is_err() {
                tracing::warn!("could not confirm abort of binding credential transaction");
            }
            return Err(error);
        }
        commit(&mut session).await.map_err(rotation_unavailable)?;
        Ok(next)
    }

    // formal: core — Write the Sandbox under the generation that was read on this session, and refuse the rotation when that write or the record did not apply. | Layer 2 binding | ProviderBinding::admit_credential_delivery decides the next Sandbox. The read and the writes share one session, so the generation guards the revision too. | binding_custody::rules::rotation_written
    async fn rotate_fenced<U: Sync, E>(
        &self,
        session: &mut ClientSession,
        binding: &ProviderBinding,
        next: &ProviderBinding,
        credential: impl FnOnce(&ProviderBinding, Option<u64>) -> Result<Option<V::Opened>, CoreError>
            + Send,
        usage: &U,
        record_saved: for<'a> fn(
            &'a U,
            &'a mut ClientSession,
            &'a Sandbox,
            u64,
        ) -> BoxFuture<'a, Result<(), E>>,
    ) -> Result<(), CoreError> {
        self.fence(session, binding).await?;
        let row = self
            .sandboxes
            .find_one(doc! {"_id": binding.sandbox_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(rotation_unavailable)?
            .ok_or_else(rotation_changed)?;
        let sandbox = (self.rows.sandbox)(&row).map_err(rotation_unavailable)?;
        let generation = captured_generation(&sandbox, &row)?;
        let following = sandbox.credential.next_generation();
        // A refused key is reported before an exhausted generation.
        let material = credential(next, following)?;
        following.ok_or_else(rotation_changed)?;
        let credential = material.ok_or_else(rotation_changed)?;
        let authority = V::view(&credential).authority.clone();
        let updated = next.admit_credential_delivery(&sandbox, authority)?;
        // Guard the exact runtime snapshot before writing either custody record.
        let written = self.write_sandbox(session, &updated, generation).await?;
        if !rotation_written(written, None) {
            return Err(rotation_changed());
        }
        let credentials = &self.credentials;
        let kept = credentials.retain(session, &credential).await;
        kept.map_err(credential_refused)?;
        record_saved(usage, session, &updated, sandbox.revision)
            .await
            .map_err(rotation_unavailable)?;
        let matched = self.write_binding(session, binding, next).await?;
        if rotation_written(written, Some(matched)) {
            Ok(())
        } else {
            Err(rotation_changed())
        }
    }

    // formal: no decision — Write the credential fields under the given generation and return the answer of the guarded write.
    async fn write_sandbox(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        generation: u64,
    ) -> Result<TransitionOutcome, CoreError> {
        let revision = integer(sandbox.revision).map_err(rotation_unavailable)?;
        let authority = record_bson(&sandbox.credential).map_err(rotation_unavailable)?;
        side_write_with_generation(
            self.sandboxes,
            session,
            sandbox.id.as_str(),
            generation,
            doc! {"$set": {
                "record.credential": authority,
                "record.updated_at": &sandbox.updated_at,
                "record.revision": revision,
                "updated_at": &sandbox.updated_at,
                "revision": revision,
            }},
        )
        .await
        .map_err(rotation_unavailable)
    }

    /// Write the next binding and say how many rows matched.
    // formal: no decision — Keep both key hashes in the history of the binding.
    async fn write_binding(
        &self,
        session: &mut ClientSession,
        binding: &ProviderBinding,
        next: &ProviderBinding,
    ) -> Result<u64, CoreError> {
        let mut row = (self.rows.write)(next).map_err(rotation_unavailable)?;
        row.remove("_id");
        let update = doc! {
            "$set": row,
            "$addToSet": {"key_history": {"$each": [&binding.key_sha256, &next.key_sha256]}},
        };
        let changed = self
            .bindings
            .update_one(doc! {"_id": &binding.binding_id}, update)
            .session(&mut *session)
            .await
            .map_err(rotation_unavailable)?;
        Ok(changed.matched_count)
    }

    // formal: no decision — Fence the binding on this session.
    async fn fence(
        &self,
        session: &mut ClientSession,
        binding: &ProviderBinding,
    ) -> Result<(), CoreError> {
        fence_binding(self.bindings, self.rows, session, binding)
            .await
            .map_err(|error| error.into_core(custody_unavailable))
    }

    // formal: no decision — Start the one session and its transaction.
    async fn open(&self) -> Result<ClientSession, mongodb::error::Error> {
        let mut session = self.client.start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }
}

/// A commit that the server did not confirm.
struct Unconfirmed;

// formal: core — Only a confirmed commit is a success. | MongoDB driver | Apply the rule to the actual commit result on this session. | binding_custody::rules::binding_commit_confirmed
async fn commit(session: &mut ClientSession) -> Result<(), Unconfirmed> {
    let outcome = commit_transaction(session).await;
    binding_commit_confirmed(&outcome)
        .then_some(())
        .ok_or(Unconfirmed)
}

/// Count up the fence of a binding and compare the whole row with the expected binding.
// formal: core — Refuse a lost revision before the row is read, and then another binding. | MongoDB driver | The caller's transaction keeps the counted row until its end. | binding_custody::rules::binding_fence
pub async fn fence_binding(
    bindings: &Collection<Document>,
    rows: BindingRows,
    session: &mut ClientSession,
    expected: &ProviderBinding,
) -> Result<(), BindingTransactionError> {
    let place = doc! {
        "_id": &expected.binding_id,
        "revision": integer(expected.revision).map_err(custody_unavailable)?,
        "document_schema_version": rows.version,
    };
    let counted = bindings
        .update_one(place, doc! {"$inc": {"admission_fence": 1_i64}})
        .session(&mut *session)
        .await
        .map_err(BindingTransactionError::Driver)?;
    fence_answer(binding_fence(counted.matched_count, None))?;
    let actual = bindings
        .find_one(doc! {"_id": &expected.binding_id})
        .session(&mut *session)
        .await
        .map_err(BindingTransactionError::Driver)?
        .map(rows.read)
        .transpose()
        .map_err(custody_unavailable)?;
    let same = actual.as_ref() == Some(expected);
    fence_answer(binding_fence(counted.matched_count, Some(same)))?;
    Ok(())
}

// formal: no decision — Give each refusal of the fence its words.
fn fence_answer(fence: BindingFence) -> Result<(), CoreError> {
    match fence {
        BindingFence::Changed => Err(invalid("binding credential fence changed")),
        BindingFence::OtherIdentity => Err(invalid("binding credential identity changed")),
        BindingFence::Counted | BindingFence::Held => Ok(()),
    }
}

// formal: core — Name the generation that guards the write, and tell a changed Sandbox from an unreadable column. | binding_custody::rules::rotation_generation
fn captured_generation(sandbox: &Sandbox, row: &Document) -> Result<u64, CoreError> {
    match rotation_generation(RotatedSandbox {
        status: sandbox.status,
        live: sandbox
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation),
        retained: sandbox.lifecycle.runtime_generation_high_water,
        stored: stored_generation(row),
    }) {
        RotationGeneration::Captured(generation) => Ok(generation),
        RotationGeneration::Refused => Err(rotation_changed()),
        RotationGeneration::Unreadable => Err(rotation_unavailable(())),
        RotationGeneration::Inconsistent => {
            tracing::warn!(sandbox_id = %sandbox.id, "binding credential rotation found inconsistent runtime authority");
            Err(rotation_changed())
        }
    }
}

/// Read the column that guards the writes of a Sandbox.
// formal: blocked — Accept both stored integer types and no other. | BSON boundary | The stored document is outside the proof. | binding_custody::the_guarding_column_is_a_stored_integer
pub fn stored_generation(row: &Document) -> Option<i64> {
    match row.get("runtime_generation") {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        _ => None,
    }
}

// formal: no decision — One fixed text for custody that could not be reached.
fn custody_unavailable<E>(_: E) -> CoreError {
    CoreError::RuntimeUnavailable("binding credential custody is unavailable".into())
}

// formal: no decision — One fixed text for a rotation that could not be finished.
fn rotation_unavailable<E>(_: E) -> CoreError {
    CoreError::RuntimeUnavailable("binding credential rotation unavailable".into())
}

// formal: no decision — One fixed text for a rotation that met another state.
fn rotation_changed() -> CoreError {
    invalid("binding credential rotation changed")
}

// formal: no decision — Keep a refused credential apart from a store that did not answer.
fn credential_refused(error: BindingCredentialError) -> CoreError {
    match error {
        BindingCredentialError::Conflict => invalid("binding credential identity conflicts"),
        BindingCredentialError::Mongo(_) => {
            CoreError::RuntimeUnavailable("binding credential store is unavailable".into())
        }
    }
}

// formal: no decision — Name a refused state.
fn invalid(text: &str) -> CoreError {
    CoreError::InvalidState(text.into())
}
