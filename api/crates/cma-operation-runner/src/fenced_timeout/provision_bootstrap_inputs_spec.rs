use cma_sandbox_domain::bootstrap_inputs::provisioning_execution_valid_result;

verus! {

pub open spec fn provision_bootstrap_home_result<H,A,T,V,E>(observation: BootstrapHomeObservation<H,A,T,V,E>, action: BootstrapHomeAction<H,A,T,E>) -> bool {
    use BootstrapHomeAction as Action;
    use BootstrapHomeObservation as Observation;
    match observation {
        Observation::Home(Some(home)) => action == Action::Validate(home),
        Observation::Validated(home, Ok(())) => action == Action::ReadAttachment(home),
        Observation::Attachment(Some(attachment)) => action == Action::BuildTarget(attachment),
        Observation::Identity(Ok(target)) => action == Action::ValidateTarget(target),
        Observation::Identity(Err(error)) => action == Action::Refuse(error),
        Observation::Target(target, Ok(())) => action == Action::Ready(target),
        Observation::Target(_, Err(error)) => action == Action::Refuse(error),
        Observation::Home(None) | Observation::Validated(_, Err(_)) | Observation::Attachment(None) => action is InvalidAuthority,
    }
}

pub open spec fn provision_bootstrap_execution_result(execution: Option<(u64,u64,u32)>, result: Option<(u64,u64,u32)>) -> bool {
    match execution {
        Some((command,total,depth)) => provisioning_execution_valid_result(command,total,depth,result is Some) && (result is Some ==> result == execution),
        None => result is None,
    }
}

pub open spec fn provision_bootstrap_clock_result<E>(sample: Result<u64,E>, result: u64) -> bool {
    match sample {
        Ok(seconds) => result == seconds,
        Err(_) => result == 0,
    }
}

pub open spec fn provision_bootstrap_fingerprint_result<T,E>(observed: Result<T,E>, result: Option<T>) -> bool {
    match observed {
        Ok(digest) => result == Some(digest),
        Err(_) => result is None,
    }
}

}
