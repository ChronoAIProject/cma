use std::sync::atomic::{AtomicBool, Ordering};

use layer2_core::{
    agent_ownership::{execution_authority, OwnershipToken},
    sandbox::{AgentLogKind, AgentUpdateOutcome},
    AgentId,
};
use layer3_adapter::{lane_fault_4306::Arm, RuntimeOutputReceipt, RuntimeOutputSource};

static FIRED: AtomicBool = AtomicBool::new(false);

pub(super) async fn hold_after_commit(
    agent_id: &AgentId,
    runtime_generation: u64,
    outcome: &AgentUpdateOutcome,
    delivery: Option<&RuntimeOutputReceipt>,
    committed: &RuntimeOutputSource,
) {
    if !outcome.turn_closed || delivery.is_none_or(|current| current.source != *committed) {
        return;
    }
    let Some(turn_sequence) = outcome.appended.iter().find_map(|entry| match entry.kind {
        AgentLogKind::TurnCompleted { turn_sequence } => Some(turn_sequence),
        _ => None,
    }) else {
        return;
    };
    let Some(authority) = execution_authority() else {
        return;
    };
    let Some(arm) = Arm::read().await else {
        return;
    };
    if claim(
        &FIRED,
        &arm,
        &authority.token,
        agent_id,
        runtime_generation,
        turn_sequence,
    ) {
        tracing::info!(
            %agent_id, turn_sequence, runtime_generation,
            instance_id = %authority.token.instance_id, epoch = authority.token.epoch,
            stream_id = %committed.stream_id, cursor = committed.cursor,
            payload_sha256 = %committed.payload_sha256,
            "terminal commit result withheld before runtime ACK"
        );
        // The surrounding Authority::run cancels this future on revocation.
        // No result from this attempt can reach the former receiver's ACK.
        std::future::pending::<()>().await;
    }
}

fn claim(
    fired: &AtomicBool,
    arm: &Arm,
    owner: &OwnershipToken,
    agent_id: &AgentId,
    generation: u64,
    turn: u64,
) -> bool {
    arm.agent_id == agent_id.as_str()
        && owner.agent_id == *agent_id
        && arm.turn_sequence == turn
        && arm.runtime_generation == generation
        && arm.former_epoch == owner.epoch
        && arm.former_instance == owner.instance_id
        && !fired.swap(true, Ordering::AcqRel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lane_fault_4306_only_claims_the_original_fixture_once() {
        let agent = AgentId("agt_fixture".into());
        let mut owner = OwnershipToken {
            agent_id: agent.clone(),
            instance_id: "former".into(),
            epoch: 3,
            protocol: 1,
        };
        let arm = Arm {
            agent_id: agent.to_string(),
            turn_sequence: 11,
            runtime_generation: 5,
            former_instance: owner.instance_id.clone(),
            former_epoch: owner.epoch,
        };
        let fired = AtomicBool::new(false);
        assert!(!claim(
            &fired,
            &arm,
            &owner,
            &AgentId("agt_other".into()),
            5,
            11
        ));
        assert!(!claim(&fired, &arm, &owner, &agent, 5, 12));
        assert!(!claim(&fired, &arm, &owner, &agent, 6, 11));
        owner.epoch = 4;
        assert!(!claim(&fired, &arm, &owner, &agent, 5, 11));
        owner.epoch = 3;
        owner.instance_id = "successor".into();
        assert!(!claim(&fired, &arm, &owner, &agent, 5, 11));
        owner.instance_id = "former".into();
        assert!(claim(&fired, &arm, &owner, &agent, 5, 11));
        assert!(!claim(&fired, &arm, &owner, &agent, 5, 11));
    }
}
