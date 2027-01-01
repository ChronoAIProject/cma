verus! {

pub open spec fn relay_public_refusal_code_rule(status: u16, code: &str) -> bool {
    match status {
        400 => code@ == "invalid_resource_operation"@,
        401 => code@ == "authentication_required"@,
        403 => code@ == "resource_forbidden"@,
        404 => code@ == "resource_not_found"@,
        405 => code@ == "method_not_allowed"@,
        409 => code@ == "resource_access_changed"@,
        429 => code@ == "share_capacity"@,
        _ => code@ == "resource_access_unavailable"@,
    }
}

pub open spec fn matches_operation(operation: Option<&str>, expected: &str) -> bool {
    operation matches Some(actual) && actual@ == expected@
}

pub open spec fn relay_public_route_is(
    method: &str, operation: Option<&str>, route: RelayPublicRoute,
) -> bool {
    let read = method@ == "GET"@ || method@ == "HEAD"@;
    let post = method@ == "POST"@;
    let delete = method@ == "DELETE"@;
    let patch = method@ == "PATCH"@;
    let put = method@ == "PUT"@;
    match route {
        RelayPublicRoute::BrowserControlRead => read && matches_operation(operation, "browser/control"),
        RelayPublicRoute::Operation(selected) => match selected {
            RelayPublicOperation::Preferences => patch && matches_operation(operation, "preferences"),
            RelayPublicOperation::Settings => patch && matches_operation(operation, "settings"),
            RelayPublicOperation::Models => read && matches_operation(operation, "models"),
            RelayPublicOperation::Skills => (read || post) && matches_operation(operation, "skills"),
            RelayPublicOperation::Recovery => post && matches_operation(operation, "recover-worktree"),
            RelayPublicOperation::Attachment => post && matches_operation(operation, "attachments"),
            RelayPublicOperation::Files(ResourceCapability::ViewDetails, false) => read && matches_operation(operation, "environment"),
            RelayPublicOperation::Files(ResourceCapability::ViewFiles, false) => read && (matches_operation(operation, "files/tree") || matches_operation(operation, "files/content") || matches_operation(operation, "files/download")),
            RelayPublicOperation::Files(ResourceCapability::OperateAgent, true) => ((post || delete) && matches_operation(operation, "files")) || (post && matches_operation(operation, "files/rename")),
            RelayPublicOperation::Files(ResourceCapability::ViewHistory, false) => (read || delete) && matches_operation(operation, "browser"),
            RelayPublicOperation::Files(ResourceCapability::ManageSharing, true) => (put && matches_operation(operation, "browser")) || (post && matches_operation(operation, "browser/control")),
            _ => false,
        },
    }
}

pub open spec fn relay_public_route_rule(
    method: &str, operation: Option<&str>, result: &Result<RelayPublicRoute, RelayPublicRefusal>,
) -> bool {
    match result {
        Ok(route) => relay_public_route_is(method, operation, *route),
        Err(RelayPublicRefusal::MissingAgentRoute) => operation is None,
        Err(RelayPublicRefusal::UnsupportedOperation) => operation is Some
            && forall|route: RelayPublicRoute| !#[trigger] relay_public_route_is(method, operation, route),
    }
}

pub open spec fn relay_browser_query_key_rule(key: &str, found: bool) -> bool {
    found <==> key@ == "operation_id"@
}

pub open spec fn relay_browser_read_rule(operation_id_present: bool, operation: &RelayPublicOperation) -> bool {
    if operation_id_present {
        *operation == RelayPublicOperation::Files(ResourceCapability::ManageSharing, false)
    } else {
        *operation == RelayPublicOperation::Files(ResourceCapability::ViewHistory, false)
    }
}

pub open spec fn relay_browser_query_rule(keys: Seq<&str>, operation: &RelayPublicOperation) -> bool {
    let supplied = exists |i: int| 0 <= i < keys.len() && relay_browser_query_key_rule(#[trigger] keys[i], true);
    relay_browser_read_rule(supplied, operation)
}



pub open spec fn relay_public_entry_rule<Access, Request>(
    access: &Option<Access>, request: &Option<Request>,
    result: &Result<(Access, Request), RelayPublicEntryRefusal>,
) -> bool {
    match result {
        Ok((port, input)) => access == &Some(*port) && request == &Some(*input),
        Err(RelayPublicEntryRefusal::Unavailable) => access is None,
        Err(RelayPublicEntryRefusal::MissingRequester) => access is Some && request is None,
    }
}


pub open spec fn relay_browser_matches_rule(observed: Option<bool>, allowed: bool) -> bool {
    allowed <==> observed != Some(false)
}


pub open spec fn relay_access_failure_rule(failure: &RelayAccessFailure, result: &RelayPublicFailure) -> bool {
    use RelayAccessFailure::*;
    use RelayAccessStoreFailure as StoreFailure;
    match result {
        RelayPublicFailure::AccountDeletionInProgress => failure is AccountDeletionInProgress,
        RelayPublicFailure::Status(code) => match *code {
            400 => failure matches Store(StoreFailure::Invalid),
            403 => failure matches Access(AccessError::Forbidden) || failure matches Membership(MembershipError::NotMember),
            404 => failure matches Access(AccessError::NotFound)
                || failure matches Store(StoreFailure::NotFound)
                || failure matches Store(StoreFailure::ShareRecipientUnavailable),
            409 => failure matches Access(AccessError::UnsafeInteractiveShare)
                || failure matches Store(StoreFailure::UnsafeInteractiveShare)
                || failure matches Store(StoreFailure::Conflict)
                || failure matches Store(StoreFailure::IdempotencyConflict),
            429 => failure matches Store(StoreFailure::Capacity),
            503 => failure is OwnerAgentSandboxMissing
                || failure matches Access(AccessError::RevalidationRequired)
                || failure matches Membership(MembershipError::InvalidEvidence)
                || failure matches Membership(MembershipError::Unavailable)
                || failure matches Store(StoreFailure::Corrupt)
                || failure matches Store(StoreFailure::Unavailable)
                || failure matches Store(StoreFailure::AgentSandboxAbsent),
            _ => false,
        },
    }
}

pub open spec fn relay_read_failure_rule(failure: &RelayReadFailure, result: &RelayPublicFailure) -> bool {
    match failure {
        RelayReadFailure::Access(RelayAccessFailure::AccountDeletionInProgress) => *result == RelayPublicFailure::AccountDeletionInProgress,
        RelayReadFailure::Forbidden => *result == RelayPublicFailure::Status(403),
        RelayReadFailure::NotFound => *result == RelayPublicFailure::Status(404),
        _ => *result == RelayPublicFailure::Status(503),
    }
}


pub open spec fn relay_public_action_rule(operation: &RelayPublicOperation, action: &RelayPublicAction) -> bool {
    match action {
        RelayPublicAction::Files(capability, mutation) => *operation == RelayPublicOperation::Files(*capability, *mutation),
        RelayPublicAction::NonFile(non_file) => match non_file {
            RelayPublicNonFile::PreferencesOrSettings => operation is Preferences || operation is Settings,
            RelayPublicNonFile::Models => operation is Models,
            RelayPublicNonFile::Skills => operation is Skills,
            RelayPublicNonFile::Recovery => operation is Recovery,
            RelayPublicNonFile::Attachment => operation is Attachment,
        },
    }
}

pub open spec fn relay_mutation_principal_rule(observed_permission: Option<bool>, allowed: bool) -> bool {
    allowed <==> observed_permission == Some(true)
}

pub open spec fn relay_file_purpose_rule<Time>(started_at: &Option<Time>, purpose: &AccessPurpose<Time>) -> bool {
    match purpose {
        AccessPurpose::Read => started_at is None,
        AccessPurpose::Mutation { started_at: original } => started_at == &Some(*original),
    }
}

pub open spec fn relay_wrapped_access_failure_rule(
    failure: &Option<RelayAccessFailure>, result: &RelayPublicFailure,
) -> bool {
    match failure {
        Some(source) => relay_access_failure_rule(source, result),
        None => *result == RelayPublicFailure::Status(503),
    }
}

}
