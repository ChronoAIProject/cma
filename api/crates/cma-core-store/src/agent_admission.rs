//! Admit an Agent once: its keys, its first input and the errors of its inserts.
use cma_kit_mongo::{record_bson, transactions::is_duplicate_key};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    sandbox::{
        agent_io::{AgentCommand, AgentCommandPolicy as _},
        store::{AgentAdmission, SandboxStoreError},
        Agent, FirstMessagePurpose, FirstMessageRecord, Workspace,
    },
    DeterministicKeyTree,
};
use mongodb::{
    bson::{doc, Bson, Document},
    error::UNKNOWN_TRANSACTION_COMMIT_RESULT,
    options::ReadConcern,
    ClientSession, Collection,
};

use crate::agent_admission_errors::ApplyError;

pub mod commit;
pub mod creation;
pub mod first_command;
pub mod parent;
pub mod placement;
pub mod records;
pub mod reuse;
pub mod reuse_history;
pub mod reuse_publication;
pub mod roster;
pub mod rules;
use rules::{
    exact_artifact, insert_refusal, replay_input_matches, session_reads_snapshot,
    workspace_successor, FirstInput, InsertRefusal, InsertTarget, PromptPurpose, ReplayInput,
};

/// The field that keeps the first input of an admission as it was requested.
pub const ADMISSION_INPUT: &str = "admission_first_input";

// formal: core — Give the Workspace its next Worktree number and revision, or refuse a used up counter. | Layer 2 Workspace | Hand over both counters and store the two results. | agent_admission::rules::workspace_successor
pub fn next_workspace(workspace: &Workspace) -> Result<Workspace, ApplyError> {
    let (number, revision) =
        workspace_successor(workspace.next_worktree_number, workspace.revision)
            .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let mut next = workspace.clone();
    next.next_worktree_number = number;
    next.revision = revision;
    Ok(next)
}

// formal: core — Name the failed insert of an aggregate of this admission. | MongoDB driver error | Name the target and read both signs of the driver error. | agent_admission::rules::insert_refusal
pub fn classify_aggregate_insert(error: mongodb::error::Error) -> ApplyError {
    insert_error(InsertTarget::Aggregate, error)
}

// formal: core — Name the failed insert of the Agent itself. | MongoDB driver error | Name the target and read both signs of the driver error. | agent_admission::rules::insert_refusal
pub fn classify_agent_insert(error: mongodb::error::Error) -> ApplyError {
    insert_error(InsertTarget::Agent, error)
}

// formal: core — Name the failed insert of a log entry. | MongoDB driver error | Name the target and read both signs of the driver error. | agent_admission::rules::insert_refusal
pub fn classify_log_insert(error: mongodb::error::Error) -> ApplyError {
    insert_error(InsertTarget::Log, error)
}

// formal: core — Report a failed insert by its target and keep every other driver error. | MongoDB driver error | Read the unknown commit label and the duplicate key of the original error. | agent_admission::rules::insert_refusal
fn insert_error(target: InsertTarget, error: mongodb::error::Error) -> ApplyError {
    let unresolved = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
    match insert_refusal(target, unresolved, is_duplicate_key(&error)) {
        InsertRefusal::Duplicate => ApplyError::Domain(SandboxStoreError::Duplicate),
        InsertRefusal::AgentDuplicate => ApplyError::AgentDuplicate,
        InsertRefusal::SequenceConflict => ApplyError::Domain(SandboxStoreError::SequenceConflict),
        InsertRefusal::Driver => ApplyError::Driver(error),
    }
}

// formal: blocked — Derive the reuse key of an admission from its owner and creation key. | JSON digest of the Layer 2 profiles | Both values are digested in this order, and nothing else of the request changes the key. | agent_admission::the_reuse_key_names_the_owner_and_the_creation_key
pub fn binding_id(admission: &AgentAdmission) -> Result<String, SandboxStoreError> {
    layer2_core::profiles::content_digest(&(
        admission.owner.as_str(),
        admission.creation_key.as_str(),
    ))
    .map_err(corrupt)
}

// formal: core — Accept only the exact stored artifact, and refuse another one at its place. | Typed equality of the artifact | Hand over both values and their own equality. | agent_admission::rules::exact_artifact
pub fn exact_artifact_matches<T: PartialEq>(
    actual: Option<&T>,
    expected: &T,
) -> Result<bool, SandboxStoreError> {
    exact_artifact(actual, expected, <T as PartialEq>::eq)
        .map_err(|_| SandboxStoreError::SequenceConflict)
}

// formal: blocked — Write the first input of an admission as evidence, or null without one. | BSON and the Layer 2 command digest | Every field keeps its name and its source, and the text is kept only as its digest. | agent_admission::the_first_input_is_kept_as_evidence
pub fn input_evidence(admission: &AgentAdmission) -> Result<Bson, SandboxStoreError> {
    let prompt = admission
        .first_message
        .as_ref()
        .map(|first| {
            let command_digest = AgentCommand::message(first.text.clone())
                .fingerprint()
                .map_err(corrupt)?;
            Ok::<_, SandboxStoreError>(doc! {
                "purpose": record_bson(&first.purpose).map_err(corrupt)?,
                "desktop": first.desktop,
                "origin_key": &first.origin_key,
                "payload_sha256": &first.payload_sha256,
                "command_sha256": command_digest,
            })
        })
        .transpose()?;
    Ok(prompt.map_or(Bson::Null, Bson::Document))
}

// formal: core — Refuse a replay whose first input is not the admitted one. | BSON equality and the Layer 2 first message | Compare the recorded evidence, or without it hand over the purposes and digests of both messages. | agent_admission::rules::replay_input_matches
pub fn require_replay_input(
    admission: &AgentAdmission,
    agent: &Agent,
    input_source: &Document,
) -> Result<(), SandboxStoreError> {
    let recorded = match input_source.get(ADMISSION_INPUT) {
        Some(admitted) => Some(admitted == &input_evidence(admission)?),
        None => None,
    };
    let input = ReplayInput {
        recorded,
        requested: admission.first_message.as_ref().map(first_input),
        retained: agent.conversation.first_message.as_ref().map(first_input),
    };
    if replay_input_matches(input) {
        Ok(())
    } else {
        Err(SandboxStoreError::AgentCreationConflict)
    }
}

#[doc(hidden)]
// formal: blocked — Name the purpose and the digest of a first message. | Layer 2 first message | Both purposes and an absent one keep their names, and the digest is the stored one. | agent_admission::a_first_message_keeps_its_purpose_and_digest
pub fn first_input(message: &FirstMessageRecord) -> FirstInput<'_> {
    FirstInput {
        purpose: message.purpose.map(|purpose| match purpose {
            FirstMessagePurpose::Setup => PromptPurpose::Setup,
            FirstMessagePurpose::Task => PromptPurpose::Task,
        }),
        payload: message.payload_sha256.as_str(),
    }
}

// formal: blocked — Derive the first command and its response from the operation, its fence and the Agent. | Deterministic key tree and String formatting | Each identity has its own prefix and purpose, and another operation, fence or Agent changes both. | agent_admission::the_first_command_has_one_identity_per_operation
pub fn command_ids_at(
    operation: &str,
    fence: u64,
    agent: &Agent,
) -> (AgentCommandId, AgentResponseId) {
    let keys = DeterministicKeyTree::new(agent.id.as_str(), operation, fence);
    (
        AgentCommandId(format!(
            "cmd_{}",
            keys.supervisor_operation_key("first_command")
        )),
        AgentResponseId(format!(
            "resp_{}",
            keys.supervisor_operation_key("first_response")
        )),
    )
}

// formal: blocked — Read one row in the snapshot of the caller's session. | MongoDB driver | The filter and the snapshot read concern reach the server, and a driver error is unavailable. | agent_admission::evidence_is_read_in_the_snapshot_of_its_session
pub async fn find_at_snapshot(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    collection
        .find_one(filter)
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
}

// formal: core — Name the snapshot read concern only on a session that reads at one time. | MongoDB driver session | Hand over the snapshot time of the caller's session. | agent_admission::rules::session_reads_snapshot
pub fn startup_evidence<'a>(
    collection: &'a Collection<Document>,
    filter: Document,
    session: &ClientSession,
) -> mongodb::action::FindOne<'a, Document> {
    let find = collection.find_one(filter);
    if session_reads_snapshot(session.snapshot_time().map(|at| (at.time, at.increment))) {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

// formal: blocked — Report damaged admission data with its own text. | String formatting | The text of the source stays readable. | agent_admission::the_first_input_is_kept_as_evidence
fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
