//! Prove a bound first message again from all its rows, in the view of the caller.
use cma_kit_mongo::majority_collection;
use layer2_core::{
    ids::LaunchId,
    sandbox::{
        agent_io::TriggerFirstMessageBinding, store::SandboxStoreError, Agent,
        AgentCreationProvenance,
    },
    trigger_domain::Launch,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{collection, corrupt, named_binding, read_binding, unavailable, BindingRows};
use crate::{
    agent_commands::records::read as read_command, agent_stop_evidence::rules::required_value,
    stale_turns::proof_budget::find_with_proof_budget,
};

#[doc(hidden)]
pub mod rules;
use rules::{onboarding_is_proved, OnboardingProof};

// formal: blocked — Read the stored binding of an Agent and require that its first message names the same one. | MongoDB driver and Layer 2 binding equality | No choice here. A binding on one side only is damage like a changed one, and both missing is the answer that there is none. | trigger_first_messages::both_copies_of_a_binding_agree
pub async fn receipt(
    rows: BindingRows<'_>,
    agent: &Agent,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<TriggerFirstMessageBinding>, SandboxStoreError> {
    let of_agent = doc! {"agent_id": agent.id.as_str()};
    let stored = find(&collection(rows.database), of_agent, session, snapshot).await?;
    let stored = stored.as_ref().map(read_binding).transpose()?;
    if stored.as_ref() != named_binding(agent) {
        return Err(corrupt(
            "Trigger first-message receipt and Agent sidecar disagree",
        ));
    }
    if let Some(binding) = &stored {
        binding.require_agent(agent).map_err(corrupt)?;
    }
    Ok(stored)
}

// formal: blocked — Prove the command and the source of a bound first message. | MongoDB driver and Layer 2 binding | No choice here. An Agent without a binding has nothing to prove, and a missing command is a conflict. | trigger_first_messages::a_bound_message_is_proved_by_all_its_rows
pub async fn require_command(
    rows: BindingRows<'_>,
    agent: &Agent,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), SandboxStoreError> {
    let Some(binding) = receipt(rows, agent, session, snapshot).await? else {
        return Ok(());
    };
    let command = binding.receipt().envelope.command_id.as_str();
    let row = required(rows.commands, command, session, snapshot).await?;
    let command = read_command(&row).map_err(corrupt)?;
    binding.require_command(&command).map_err(corrupt)?;
    require_source(rows, agent, &binding, session, snapshot).await?;
    Ok(())
}

// formal: blocked — Read the stored source that has authorized a bound first message again. | MongoDB driver and Layer 2 binding | No choice here. A binding with a Launch is proved by that Launch, and every other one by the creation of its Agent. | trigger_first_messages::a_bound_message_is_proved_by_all_its_rows
pub async fn require_source(
    rows: BindingRows<'_>,
    agent: &Agent,
    binding: &TriggerFirstMessageBinding,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<Launch>, SandboxStoreError> {
    if let Some(launch) = binding.launch_id() {
        let launch = require_launch(rows, launch, binding, session, snapshot).await?;
        return Ok(Some(launch));
    }
    let row = required(rows.provenance, agent.id.as_str(), session, snapshot).await?;
    require_onboarding(&(rows.read_provenance)(&row)?, agent, binding)?;
    Ok(None)
}

// formal: core — Prove an onboarding by the stored creation of its Agent. | Layer 2 creation record and binding | A missing creator is never the actor of the command. | trigger_first_messages::replay::rules::onboarding_is_proved
fn require_onboarding(
    created: &AgentCreationProvenance,
    agent: &Agent,
    binding: &TriggerFirstMessageBinding,
) -> Result<(), SandboxStoreError> {
    let envelope = &binding.receipt().envelope;
    let proof = OnboardingProof {
        is_onboarding: binding.is_onboarding(),
        created_at: (&created.agent_created_at, &agent.created_at),
        fingerprint: (&created.creation_fingerprint, &agent.creation_fingerprint),
        same_origin: created.provisioning_origin == agent.origin,
        same_owner: created.owner == envelope.owner,
        same_creator: created.created_by.as_ref() == Some(&envelope.actor),
    };
    if onboarding_is_proved(proof) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

// formal: blocked — Prove the Launch of a binding and the stored receipt of its input. | MongoDB driver, Layer 2 binding and the application's Launch readers | No choice here. A missing Launch is a conflict, and a missing input receipt goes to its own reader. | trigger_first_messages::a_bound_message_is_proved_by_all_its_rows
async fn require_launch(
    rows: BindingRows<'_>,
    id: &LaunchId,
    binding: &TriggerFirstMessageBinding,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Launch, SandboxStoreError> {
    let launches = majority_collection(rows.database, "trigger_launches");
    let row = required(&launches, id.as_str(), session, snapshot).await?;
    let launch = (rows.read_launch)(&row).map_err(corrupt)?;
    binding.require_launch(&launch).map_err(corrupt)?;
    let inputs = majority_collection(rows.database, "trigger_launch_input_protocols");
    let of_launch = doc! {"_id": id.as_str()};
    let input = find(&inputs, of_launch, session, snapshot).await?;
    (rows.require_input)(&launch, input).map_err(corrupt)?;
    Ok(launch)
}

// formal: core — Read one row by its identity, or report a conflict. | MongoDB driver | The row is returned unchanged. | agent_stop_evidence::rules::required_value
async fn required(
    rows: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Document, SandboxStoreError> {
    let row = find(rows, doc! {"_id": id}, session, snapshot).await?;
    required_value(row, SandboxStoreError::Conflict)
}

// formal: no decision — Read a row within the proof budget of a running publication.
async fn find(
    rows: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<Document>, SandboxStoreError> {
    find_with_proof_budget(rows, filter, session, snapshot)
        .await
        .map_err(unavailable)
}
