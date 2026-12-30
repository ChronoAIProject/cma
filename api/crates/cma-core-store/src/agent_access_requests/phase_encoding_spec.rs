verus! {
    pub open spec fn persisted_phases() -> Seq<AgentAccessPhase> {
        seq![
            AgentAccessPhase::Pending,
            AgentAccessPhase::Connecting,
            AgentAccessPhase::WaitingQuiet,
            AgentAccessPhase::Updating,
            AgentAccessPhase::Pausing,
            AgentAccessPhase::Granting,
            AgentAccessPhase::Reviving,
            AgentAccessPhase::Notifying,
            AgentAccessPhase::Succeeded,
            AgentAccessPhase::Denied,
            AgentAccessPhase::Failed,
        ]
    }

    pub open spec fn phase_to_wire_rule(phase: AgentAccessPhase, index: usize) -> bool {
        index < persisted_phases().len() && persisted_phases()[index as int] == phase
    }

    pub open spec fn phase_from_wire_rule(index: usize, phase: Option<AgentAccessPhase>) -> bool {
        if index < persisted_phases().len() {
            phase == Some(persisted_phases()[index as int])
        } else {
            phase.is_none()
        }
    }
}
