verus! {

pub open spec fn create_credential_dispatch_result<Pending, Material, StoreError, Validation, Time>(
    observed: CreateCredentialObservation<'_, Pending, Material, StoreError, Validation, Time>,
    action: CreateCredentialAction<'_, Material, StoreError, Time>,
) -> bool {
    use CreateCredentialAction as Action;
    use CreateCredentialObservation as Observation;

    match observed {
        Observation::Admission(sandbox, operation) => {
            let custody = cma_sandbox_domain::lease::lease_facts(&operation.lease);
            let admitted = sandbox.0@ == operation.sandbox_id.0@
                && (custody.1 is ProvisionSandbox
                    || custody.1 is ClaimPreparedSandbox)
                && custody.7 is Executing;
            &&& (action is Validate) <==> admitted
            &&& (action is InvalidAdmission) <==> !admitted
        },
        Observation::Validated(validation) => {
            &&& (action is ReadSource) <==> validation is Ok
            &&& (action is InvalidAdmission) <==> validation is Err
        },
        Observation::Source(source, sandbox, generation) => {
            let managed = source is Managed || source is ManagedConnection;
            &&& (action is CheckManaged) <==> managed
            &&& (!managed ==> action == Action::ReadSupplied(sandbox, generation))
        },
        Observation::Managed(pending, generation, operation, sampled_at) => {
            let first = pending is None && generation == 0;
            &&& (first ==> action == Action::IssueManaged(operation, 1, sampled_at))
            &&& (!first ==> action is Uncertain)
        },
        Observation::Supplied(stored) => match stored {
            Ok(Some(material)) => action == Action::QualifySupplied(material),
            Ok(None) => action is Uncertain,
            Err(error) => action == Action::StoreFailure(error),
        },
    }
}

}
