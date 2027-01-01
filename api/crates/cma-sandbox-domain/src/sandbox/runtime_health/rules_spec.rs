verus! {

pub open spec fn observed_process_rule(process: ObservedProcess<'_>, same: Option<bool>) -> bool {
    let unarmed = process.credential_delivered && !process.credential_ready && process.agent_processes > 0;
    same == if process.identity_matches != Some(true) || unarmed {
        None
    } else {
        Some(process.recorded_boot is Some ==> process.recorded_boot->0@ == process.observed_boot@)
    }
}

pub open spec fn boot_record_rule(observation: BootObservation, record: Option<BootRecord>) -> bool {
    let current = observation.at is Some
        && (observation.updated_at is Some ==> observation.updated_at->0 <= observation.at->0);
    record == if observation.same_process != Some(true) || !current {
        None
    } else if observation.recorded {
        Some(BootRecord::Keep)
    } else if observation.revision < u64::MAX {
        Some(BootRecord::Write { revision: (observation.revision + 1) as u64 })
    } else {
        None
    }
}

pub open spec fn boot_binding_match_rule(
    retained: Option<&RuntimeBinding>, expected: &RuntimeBinding, matches: bool,
) -> bool {
    matches == match retained {
        None => false,
        Some(binding) =>
            crate::runtime_binding::exact_runtime_binding_fields(binding)
                == crate::runtime_binding::exact_runtime_binding_fields(expected),
    }
}

} // verus!
