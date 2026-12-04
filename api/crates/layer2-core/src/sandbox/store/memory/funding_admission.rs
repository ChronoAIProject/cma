use crate::sandbox::{
    agent_io::{
        BeginFundingAdmission, CommandLedgerError, CommandReservation, FundingAdmissionAttempt,
    },
    store::InMemorySandboxStore,
    SandboxStatus,
};

pub(super) fn begin(
    store: &InMemorySandboxStore,
    request: &CommandReservation,
) -> Result<BeginFundingAdmission, CommandLedgerError> {
    request.validate()?;
    let mut state = store.lock();
    let key = (request.scope(), request.key_sha256.clone());
    if let Some(id) = state.agent_command_keys.get(&key) {
        let record = state
            .agent_commands
            .get(id)
            .ok_or(CommandLedgerError::Corrupt)?;
        return Ok(BeginFundingAdmission::Existing(Box::new(record.clone())));
    }
    let key = FundingAdmissionAttempt::key(request);
    let decision = FundingAdmissionAttempt::start(
        state.funding_admission_attempts.get(&key),
        request,
        std::time::SystemTime::now(),
    )?;
    if let BeginFundingAdmission::Started(attempt) = &decision {
        match state
            .sandboxes
            .get(&request.parent.sandbox_id)
            .map(|parent| parent.status)
        {
            Some(SandboxStatus::Retiring | SandboxStatus::Retired) => {
                return Err(CommandLedgerError::NotAdmissible)
            }
            None => return Err(CommandLedgerError::NotFound),
            _ => {}
        }
        state
            .funding_admission_attempts
            .insert(key, attempt.clone());
    }
    Ok(decision)
}
