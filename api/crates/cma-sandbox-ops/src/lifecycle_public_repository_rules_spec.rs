verus! {

pub open spec fn lifecycle_public_image_allocation_rule(
    writer: Option<bool>, managed: Option<bool>, image: Option<&str>,
    qualified: Option<&[&str]>, result: bool,
) -> bool {
    result <==> (
        writer == Some(true) && managed == Some(true) && image.is_some() && qualified.is_some()
        && exists|j: int| 0 <= j < qualified.unwrap()@.len()
            && (#[trigger] qualified.unwrap()@[j])@ == image.unwrap()@
    )
}

pub open spec fn lifecycle_public_pin_matches_rule(
    expected: LifecyclePublicPin<'_>, observed: LifecyclePublicResolution<'_>, result: bool,
) -> bool {
    result <==> match observed {
        LifecyclePublicResolution::Resolved(actual) =>
            actual.url@ == expected.url@ && actual.commit@ == expected.commit@,
        _ => false,
    }
}


pub open spec fn public_owner_match(operation: &str, row: LifecyclePublicOwnedSandbox<'_>) -> bool {
    row.lifecycle_operation.is_some() && row.lifecycle_operation.unwrap()@ == operation@
}

pub open spec fn unique_public_allocation(
    operation: &str, previous: Option<&str>, page: Seq<LifecyclePublicOwnedSandbox<'_>>,
    consumed: int, found: Option<&str>,
) -> bool {
    match previous {
        Some(id) => found == Some(id) && forall|j: int| 0 <= j < consumed
            ==> !public_owner_match(operation, #[trigger] page[j]),
        None => match found {
            None => forall|j: int| 0 <= j < consumed ==> !public_owner_match(operation, #[trigger] page[j]),
            Some(id) => exists|j: int| 0 <= j < consumed && public_owner_match(operation, #[trigger] page[j])
                && page[j].id == id && forall|k: int| 0 <= k < consumed && k != j
                    ==> !public_owner_match(operation, #[trigger] page[k]),
        },
    }
}

pub open spec fn lifecycle_public_owned_allocation_rule(
    operation: &str, previous: Option<&str>, page: &[LifecyclePublicOwnedSandbox<'_>],
    result: LifecyclePublicOwnedAllocation<'_>,
) -> bool {
    match result {
        LifecyclePublicOwnedAllocation::Absent =>
            unique_public_allocation(operation, previous, page@, page@.len() as int, None),
        LifecyclePublicOwnedAllocation::Found(id) =>
            unique_public_allocation(operation, previous, page@, page@.len() as int, Some(id)),
        LifecyclePublicOwnedAllocation::Duplicate =>
            (previous.is_some() && exists|j: int| 0 <= j < page@.len()
                && public_owner_match(operation, #[trigger] page@[j]))
            || (exists|j: int, k: int| 0 <= j < k < page@.len()
                && public_owner_match(operation, #[trigger] page@[j])
                && public_owner_match(operation, #[trigger] page@[k])),
    }
}


pub open spec fn lifecycle_public_retry_route_rule(
    message: Option<&str>, sandbox: Option<&str>, result: LifecyclePublicRetryRoute,
) -> bool {
    match result {
        LifecyclePublicRetryRoute::MissingTask => message.is_none(),
        LifecyclePublicRetryRoute::UseExisting => message.is_some() && sandbox.is_some(),
        LifecyclePublicRetryRoute::RecoverOwned => message.is_some() && sandbox.is_none(),
    }
}

pub open spec fn lifecycle_public_pin_application_rule(
    pin: LifecyclePublicPin, archive_available: bool, repository_present: bool,
    result: Option<LifecyclePublicPin>,
) -> bool {
    if archive_available && repository_present {
        result == Some(pin)
    } else {
        result.is_none()
    }
}
}
