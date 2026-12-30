verus! {
pub open spec fn bind_activation_result(
    ready: bool,
    activation: Option<&str>,
    inventory: Option<&str>,
    requested: NamespaceBinding<'_>,
    result: Result<NamespaceBinding<'_>, DocumentError>,
) -> bool {
    let matches_ready = ready && activation is Some && activation->Some_0@ == requested.activation@
        && inventory is Some && inventory->Some_0@ == requested.inventory@;
    if matches_ready {
        result is Ok && result->Ok_0.activation@ == requested.activation@
            && result->Ok_0.inventory@ == requested.inventory@
            && result->Ok_0.namespace@ == requested.namespace@
    } else {
        result == Err(DocumentError::Conflict)
    }
}

pub open spec fn binding_readback_result(activation: &str, inventory: &str, requested_activation: &str, requested_inventory: &str, enabled: Result<bool, DocumentError>, result: Result<(), DocumentError>) -> bool {
    let installed = activation@ == requested_activation@ && inventory@ == requested_inventory@;
    result == if !installed { Err(DocumentError::Conflict) }
        else if enabled is Err { Err(enabled->Err_0) }
        else if enabled == Ok(true) { Ok(()) }
        else { Err(DocumentError::Conflict) }
}

pub open spec fn verify_binding_result(required: bool, activation: bool, bound: bool, result: Result<bool, DocumentError>) -> bool {
    &&& (result == Err(DocumentError::Unavailable)) == (required && !activation)
    &&& (result == Ok(true)) == (activation && (required || bound))
    &&& (result == Ok(false)) == (!required && (!activation || !bound))
}

pub open spec fn reclamation_readiness_result(binding_valid: bool, generation: Result<bool, DocumentError>, result: Result<bool, DocumentError>) -> bool {
    result == if binding_valid { generation } else { Ok(false) }
}

pub open spec fn require_generations_result(enabled: bool, result: Result<(), DocumentError>) -> bool {
    result == if enabled { Ok(()) } else { Err(DocumentError::Unavailable) }
}
}
