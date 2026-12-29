//! Create-only synthetic qualification of original-byte retention and cold
//! completion. It supplies no real-home exclusion or activation authority.
use std::path::Path;

use cma_runtime_wire::agent::{AgentHomeRemoveRequest, AgentSlot};
use cma_runtime_wire::runtime_ledger_collection::CollectionGroup;
use sha2::{Digest, Sha256};

use super::{
    invalid, Archive, BoundedReceiptReference, GroupProof, PreparedBoundedReceipt, Version,
};
use crate::mutation_journal::Operation;
use crate::mutation_ledger::{
    Descendants, Ledger, Mutation, MutationEntry, MutationLifetime, MutationOutcome, MutationScope,
};
use crate::{config::RuntimeConfig, failure::Result, ledger_reclamation::CollectionEvidence};

pub(super) async fn run(path: &Path, config: &RuntimeConfig) -> Result<()> {
    let id = uuid::Uuid::new_v4().to_string();
    let mut original = None;
    let (mut source, reopen) = Ledger::create_historical_sample_with_reopen(
        path.with_extension("source"),
        config.clone(),
        16_384,
    )
    .await?;
    let original_store = source.store_id().await?;
    let mut previous_revision = 0;
    for (index, name) in ["collection-first", "collection-later"]
        .into_iter()
        .enumerate()
    {
        let operation = Operation::remove_agent_home(&AgentHomeRemoveRequest::new(
            format!("agent:{name}:home:remove:v1"),
            AgentSlot::new(name),
        ));
        source.admit(5, vec![operation.clone()]).await?;
        let entry = source.begin(operation.clone()).await?;
        source
            .finish(
                entry
                    .record
                    .completed(&super::probe::historical_home_removal(&operation, name))?,
            )
            .await?;
        let mut cursor = None;
        let mut context = None;
        let mut rows = Vec::new();
        loop {
            let page = source.retirement_inventory(cursor).await?;
            context.get_or_insert(page.context);
            rows.extend(page.rows);
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
        let context = context.ok_or_else(invalid)?;
        if context.revision()? <= previous_revision {
            return Err(invalid());
        }
        let key = super::group_key(&operation);
        let (binding, bytes) = super::collection_probe::artifacts(
            config,
            &id,
            context.revision()?,
            CollectionGroup::Agent {
                agent_id: name.into(),
            },
        )?;
        let evidence = CollectionEvidence::parse(&binding, &key, bytes.clone())?;
        let mut hash = Sha256::new();
        context.hash_into(&mut hash);
        for row in &rows {
            row.hash_into(&mut hash);
        }
        let proof = GroupProof {
            key,
            source_sha256: format!("{:x}", hash.finalize()),
            observation_sha256: evidence.observation_sha256().into(),
            records: rows.len() as u32,
        };
        let archive = Archive::open_version(
            path.into(),
            config.clone(),
            id.clone(),
            index == 0,
            256,
            Version::Collection,
        )
        .await?;
        let reference = archive.retain_collection(evidence, "a".repeat(64)).await?;
        if archive.pending_collection(binding.clone()).await? != Some(reference.clone())
            || archive.require_ready().await.is_ok()
            || archive
                .read_collection(binding.clone(), reference.clone())
                .await?
                .originals()
                != bytes.each_ref().map(Vec::as_slice)
        {
            return Err(invalid());
        }
        archive
            .prepare_indexed(
                proof.clone(),
                context,
                move |i| Ok(rows[i as usize].clone()),
            )
            .await?;
        let completed = super::complete_collection_held(
            archive,
            source,
            binding.clone(),
            reference.clone(),
            proof.clone(),
            (),
        )
        .await?;
        source = Ledger::reopen_historical_sample(&reopen).await?;
        let after = source.snapshot().await?;
        if source.store_id().await? != original_store
            || after.revision as u64 != completed.after_revision
            || after.operations != 0
            || after.authority != 0
            || after.terminal != 0
            || after.reserved_bytes != 0
        {
            return Err(invalid());
        }
        previous_revision = completed.after_revision;
        if index == 0 {
            original = Some((binding, reference, proof, completed));
        }
        let archive = Archive::open_version(
            path.into(),
            config.clone(),
            id.clone(),
            false,
            256,
            Version::Collection,
        )
        .await?;
        archive.require_ready().await?;
        if archive.authorize(&[operation]).await.is_ok() {
            return Err(invalid());
        }
        archive.close().await?;
    }
    source.close().await?;
    drop(reopen);
    std::fs::remove_dir_all(path.with_extension("source")).map_err(|_| invalid())?;
    // Read the first cold acknowledgement after another collection has
    // completed. Its exact receipt must remain available from the archive.
    let (binding, reference, proof, expected) = original.ok_or_else(invalid)?;
    let archive = Archive::open_version(
        path.into(),
        config.clone(),
        id.clone(),
        false,
        256,
        Version::Collection,
    )
    .await?;
    if archive.collection_completion(binding, reference).await? != Some(expected)
        || !archive.verify_indexed(proof).await?.complete
    {
        return Err(invalid());
    }
    archive.close().await?;
    if let Ok(old) = Archive::open_version(
        path.into(),
        config.clone(),
        id,
        false,
        256,
        Version::Indexed,
    )
    .await
    {
        old.close().await?;
        return Err(invalid());
    }
    // The historical proof is already checked. Reuse its synthetic allocation
    // for the new evidence format within the image probe's fixed disk budget.
    std::fs::remove_dir_all(path).map_err(|_| invalid())?;
    qualify_bounded(path, config).await
}

async fn qualify_bounded(path: &Path, config: &RuntimeConfig) -> Result<()> {
    use cma_runtime_wire::wire::v4::PurgeAgentSlotReceipt;

    let archive_id = uuid::Uuid::new_v4().to_string();
    let source = Ledger::open(path.with_extension("source"), config.clone(), true, 16_384).await?;
    let store_id = source.store_id().await?;
    let mutation = Mutation {
        scope: MutationScope::AgentSlot {
            workspace: "workspace".into(),
            slot: "bounded-sample".into(),
        },
        action: "purge_agent_slot",
        rt_op_id: format!("{:x}", Sha256::digest(b"bounded-sample-purge")),
        originating_fence: 1,
        fingerprint: Sha256::digest(b"bounded-sample-purge-request").into(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: Some("workspace".into()),
        historical_worktree: Some("bounded-sample".into()),
    };
    let archive = Archive::open_version(
        path.into(),
        config.clone(),
        archive_id.clone(),
        true,
        256,
        Version::Bounded,
    )
    .await?;
    let permit = source
        .admit_mutation(1, mutation.clone())
        .await?
        .map_err(|_| invalid())?;
    if !matches!(
        source
            .begin_mutation(&permit)
            .await?
            .map_err(|_| invalid())?,
        MutationEntry::New
    ) || archive
        .prepare_bounded_retirement_evidence(&source, store_id.clone(), mutation.clone())
        .await
        .is_ok()
    {
        return Err(invalid());
    }
    let receipt = PurgeAgentSlotReceipt {
        rt_op_id: mutation.rt_op_id.clone(),
        slot: AgentSlot::new("bounded-sample"),
    };
    source
        .finish_mutation(
            &permit,
            MutationOutcome::Completed {
                receipt: serde_json::to_value(&receipt).map_err(|_| invalid())?,
            },
        )
        .await?
        .map_err(|_| invalid())?;
    let prepared: PreparedBoundedReceipt = archive
        .prepare_bounded_retirement_evidence(&source, store_id, mutation.clone())
        .await?;
    let reference: BoundedReceiptReference = prepared.reference().clone();
    archive
        .publish_bounded_retirement_evidence(prepared)
        .await?;
    archive.close().await?;
    source.close().await?;
    let archive = Archive::open_version(
        path.into(),
        config.clone(),
        archive_id,
        false,
        256,
        Version::Bounded,
    )
    .await?;
    let evidence = archive
        .read_bounded_retirement_evidence(reference, mutation)
        .await?;
    if evidence.receipt() != &receipt || archive.require_ready().await.is_ok() {
        return Err(invalid());
    }
    archive.close().await
}
