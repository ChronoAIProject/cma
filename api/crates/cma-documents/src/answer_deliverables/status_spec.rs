verus! {
pub open spec fn deliverable_read_port_result<T, A, R, F>(
    port: Option<T>,
    result: Result<T, DeliverableError<A, R, F>>,
) -> bool {
    result == match port {
        Some(port) => Ok(port),
        None => Err(DeliverableError::Unavailable),
    }
}

pub open spec fn deliverable_file_target_result<A, R, F>(
    requested: &str,
    received: &str,
    result: Result<(), DeliverableError<A, R, F>>,
) -> bool {
    result == if requested@ == received@ { Ok(()) } else { Err(DeliverableError::Invalid) }
}

pub open spec fn deliverable_runtime_refusal_result<A, R, F>(
    refusal: DeliverableRuntimeRefusal,
    result: DeliverableError<A, R, F>,
) -> bool {
    result == match refusal {
        DeliverableRuntimeRefusal::Unavailable => DeliverableError::Unavailable,
        DeliverableRuntimeRefusal::NotFound => DeliverableError::NotFound,
    }
}

#[verifier::prophetic]
pub open spec fn deliverable_service_status_result<'a, A, R, F, File, Artifact>(
    observed: &'a Result<DeliverableStatus, DeliverableError<A, R, F>>,
    file_failure: File, artifact_refused: Artifact, result: DeliverableStatus,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
    Artifact: FnOnce(&'a R) -> bool,
{
    use crate::deliverable_status::deliverable_read_status_result;
    match observed {
        Ok(status) => result == *status,
        Err(DeliverableError::Changed) => result is Changed,
        Err(DeliverableError::File(error)) =>
            exists|failure: ObservedDeliverableFailure| #[trigger] file_failure.ensures((error,), failure)
                && deliverable_read_status_result(Err(failure), result),
        Err(DeliverableError::Document(error)) =>
            result == if error is NotFound { DeliverableStatus::Denied } else { DeliverableStatus::Unavailable },
        Err(DeliverableError::Artifact(error)) =>
            (result is Denied && artifact_refused.ensures((error,), true))
                || (result is Unavailable && artifact_refused.ensures((error,), false)),
        _ => result is Unavailable,
    }
}

#[verifier::prophetic]
pub open spec fn runtime_file_fallback_result<'a, T, A, R, F, File>(
    first: &'a Result<T, DeliverableError<A, R, F>>,
    relative: Seq<u8>, prefix: &[u8], classify: File, result: bool,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
{
    match first {
        Err(DeliverableError::File(error)) =>
            exists|failure: ObservedDeliverableFailure| #[trigger] classify.ensures((error,), failure)
                && (result <==> failure is FileMissing && relative.len() > 0
                    && !crate::rules::is_prefix(relative, prefix@ + seq![b'/'])),
        _ => !result,
    }
}

#[verifier::prophetic]
pub open spec fn retained_file_read_changed_result<'a, A, R, F, File>(
    observed: &'a DeliverableError<A, R, F>, classify: File, result: bool,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
{
    match observed {
        DeliverableError::File(error) =>
            exists|failure: ObservedDeliverableFailure| #[trigger] classify.ensures((error,), failure)
                && (result <==> failure is FileTooLarge),
        _ => !result,
    }
}

#[verifier::prophetic]
pub open spec fn deliverable_service_status_callbacks<'a, A, R, F, File, Artifact>(
    observed: &'a Result<DeliverableStatus, DeliverableError<A, R, F>>,
    file_failure: File, artifact_refused: Artifact,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
    Artifact: FnOnce(&'a R) -> bool,
{
    match observed {
        Err(DeliverableError::File(error)) => file_failure.requires((error,))
            && crate::agent_artifact_authority::unique_artifact_observation_at(file_failure, error),
        Err(DeliverableError::Artifact(error)) => artifact_refused.requires((error,))
            && crate::agent_artifact_authority::unique_artifact_observation_at(artifact_refused, error),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn runtime_file_fallback_callback<'a, T, A, R, F, File>(
    first: &'a Result<T, DeliverableError<A, R, F>>, classify: File,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
{
    match first {
        Err(DeliverableError::File(error)) => classify.requires((error,))
            && crate::agent_artifact_authority::unique_artifact_observation_at(classify, error),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn retained_file_read_changed_callback<'a, A, R, F, File>(
    observed: &'a DeliverableError<A, R, F>, classify: File,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
{
    match observed {
        DeliverableError::File(error) => classify.requires((error,))
            && crate::agent_artifact_authority::unique_artifact_observation_at(classify, error),
        _ => true,
    }
}
}
