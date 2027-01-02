//! Read whether a committed operation stopped one runtime, and what took its place.
use layer2_core::sandbox::Sandbox;
use layer3_adapter::owner_protocol::{
    CommittedReceiverStop, ReceiverReplacement, ReceiverSettlementFailure,
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
};

use super::{
    bound, committed_generation, committed_replacement, replacement_lease,
    rules::{binding_covers, covered_generation, runtime_retired, RetiredParent},
    ReadSeal, ReceiverReaders,
};
use crate::CoreStore;

/// One Sandbox with its row, or nothing when no row answers the filter.
// formal: blocked — Read one Sandbox from a majority. | MongoDB driver and the lent decoder | A failed read is unavailable and a row that cannot be decoded is invalid. | receiver_pause::each_lookup_reads_its_own_rows_from_a_majority
async fn read(
    core: &CoreStore,
    readers: &ReceiverReaders,
    filter: Document,
) -> Result<Option<(Document, Sandbox)>, ReceiverSettlementFailure> {
    let row = core
        .sandboxes()
        .find_one(filter)
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|_| ReceiverSettlementFailure::Unavailable)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let sandbox = (readers.sandbox)(&row).map_err(|_| ReceiverSettlementFailure::Invalid)?;
    Ok(Some((row, sandbox)))
}

/// The generation of this runtime that a committed Pause left stopped.
// formal: core — Report the stopped generation of a paused or retiring Sandbox. | MongoDB driver | One majority read names the Sandbox and both states. | agent_receiver_pause::rules::pause_holder
pub async fn paused_generation(
    core: &CoreStore,
    readers: &ReceiverReaders,
    sandbox_id: &str,
    runtime: &str,
) -> Result<Option<u64>, ReceiverSettlementFailure> {
    let filter = doc! {
        "_id": sandbox_id,
        "status": {"$in": ["paused", "retiring"]},
    };
    let Some((row, sandbox)) = read(core, readers, filter).await? else {
        return Ok(None);
    };
    Ok(committed_generation(&row, &sandbox, runtime, readers.seal))
}

/// What a committed Revive or image update put in the place of this generation.
// formal: core — Report the successor of a runtime that an active or retiring Sandbox still names. | MongoDB driver | One majority read names the Sandbox, both states and the runtime. | agent_receiver_pause::rules::replacement_holder
pub async fn replacement(
    core: &CoreStore,
    readers: &ReceiverReaders,
    sandbox_id: &str,
    runtime: &str,
    captured: u64,
) -> Result<Option<ReceiverReplacement>, ReceiverSettlementFailure> {
    let filter = doc! {
        "_id": sandbox_id,
        "status": {"$in": ["active", "retiring"]},
        "record.runtime.runtime_id": runtime,
        "$or": replaced_rows(),
    };
    let Some((row, sandbox)) = read(core, readers, filter).await? else {
        return Ok(None);
    };
    Ok(receiver_replacement(
        &row,
        &sandbox,
        runtime,
        captured,
        readers.seal,
    ))
}

// formal: blocked — Name the rows that keep a replacement. | BSON and MongoDB filter | Preselection only. Revive and image update are judged by their recorded replacement rules. | receiver_pause::each_lookup_reads_its_own_rows_from_a_majority
fn replaced_rows() -> [Document; 2] {
    [
        doc! {"op_revive_receiver_predecessor": {"$exists": true}},
        doc! {"op_image_update_result": {"$exists": true}},
    ]
}

/// Every committed end of this generation, read at once.
// formal: core — Report the Pause, the replacement and the retirement that ended this generation. | MongoDB driver | One majority read names the Sandbox and every state that can hold such an end. Without a row nothing ended it. Also decided by agent_receiver_pause::rules::pause_holder, agent_receiver_pause::rules::replacement_holder and agent_receiver_pause::rules::runtime_retired. | agent_receiver_pause::rules::covered_generation
pub async fn receiver_stop(
    core: &CoreStore,
    readers: &ReceiverReaders,
    sandbox_id: &str,
    runtime: &str,
    captured: u64,
) -> Result<CommittedReceiverStop, ReceiverSettlementFailure> {
    let filter = doc! {
        "_id": sandbox_id,
        "$or": [
            {"status": {"$in": ["paused", "retiring", "retired"]}},
            {
                "status": "active",
                "record.runtime.runtime_id": runtime,
                "$or": replaced_rows(),
            },
        ],
    };
    let Some((row, sandbox)) = read(core, readers, filter).await? else {
        return Ok(CommittedReceiverStop::default());
    };
    let stopped = committed_generation(&row, &sandbox, runtime, readers.seal);
    Ok(CommittedReceiverStop {
        paused_generation: covered_generation(stopped, captured),
        replacement: receiver_replacement(&row, &sandbox, runtime, captured, readers.seal),
        retired: committed_retirement(&row, &sandbox, runtime, captured, readers),
    })
}

/// The successor of this runtime when its replacement covers the captured generation.
// formal: core — Report a successor only for a generation that its predecessor covers. | BSON and Serde decoder | The lease of the replacement is found before its records are read. Also decided by agent_receiver_pause::rules::replacement_holder and agent_receiver_pause::rules::replacement_kind. | agent_receiver_pause::rules::binding_covers
pub fn receiver_replacement(
    row: &Document,
    sandbox: &Sandbox,
    runtime: &str,
    captured: u64,
    seal: ReadSeal,
) -> Option<ReceiverReplacement> {
    let lease = replacement_lease(row, sandbox, seal)?;
    let (original, replacement) = committed_replacement(row, sandbox, &lease)?;
    binding_covers(Some(bound(&original)), runtime, captured).then_some(replacement)
}

/// Report whether a sealed retirement ended this generation.
// formal: core — Compare the generation with every runtime that a sealed Sandbox still names. | Layer 2 Sandbox and the lent readers | The seal and the native runtime of each Home are read by the application. | agent_receiver_pause::rules::runtime_retired
pub fn committed_retirement(
    row: &Document,
    sandbox: &Sandbox,
    runtime: &str,
    captured: u64,
    readers: &ReceiverReaders,
) -> bool {
    let lifecycle = &sandbox.lifecycle;
    let sealed = match sandbox.operation_lease() {
        Some(lease) => (readers.seal)(row, sandbox, lease).is_some(),
        None => false,
    };
    let superseded = lifecycle.superseded_homes.iter();
    let homes: Vec<Option<String>> = lifecycle
        .home
        .as_deref()
        .into_iter()
        .chain(superseded.map(|superseded| superseded.home.as_ref()))
        .map(readers.native_runtime)
        .collect();
    let homes: Vec<Option<&str>> = homes.iter().map(Option::as_deref).collect();
    let parent = RetiredParent {
        status: sandbox.status,
        sealed,
        high_water: lifecycle.runtime_generation_high_water,
        runtime: sandbox.runtime.as_ref().map(bound),
        suspended: lifecycle.suspended_runtime.as_deref().map(bound),
    };
    runtime_retired(&parent, &homes, runtime, captured)
}
