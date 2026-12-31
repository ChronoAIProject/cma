use cma_types::ServiceId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_services_spec.rs");

// Rule — Accept 1 to 32 nonempty ASCII service names with at most 128 bytes each.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures access_service_selection_result(names@, invalid, result),
))]
pub fn validate_access_services<E>(names: &[String], invalid: E) -> Result<(), E> {
    if names.is_empty() || names.len() > 32 {
        return Err(invalid);
    }

    let mut next_name = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= names.len() <= 32,
            0 <= next_name <= names.len(),
            forall|i: int| 0 <= i < next_name ==> access_service_name(access_service_utf8(#[trigger] names@[i])),
        decreases names.len() - next_name,
    ))]
    while next_name < names.len() {
        if !scope_service_name_valid(names[next_name].as_str()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!access_service_name(access_service_utf8(names@[next_name as int])));
                assert(!access_service_selection_valid(names@));
            }
            return Err(invalid);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(access_service_name(access_service_utf8(names@[next_name as int])));
        }
        next_name += 1;
    }
    Ok(())
}

/// A live scope name uses the ASCII service alphabet and at most 128 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures scope_service_name_rule(name@, result)
))]
pub fn scope_service_name_valid(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool =>
                ensures result == access_service_byte(*byte),
            ))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'),
        )
}

/// Validate the original service IDs. The caller owns sorting and duplicate handling.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures scope_service_ids_rule(services@, result)
))]
pub fn scope_service_ids_valid(services: &[ServiceId]) -> bool {
    if services.is_empty() || services.len() > 32 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= services.len() <= 32, index <= services.len(),
            forall|i: int| 0 <= i < index
                ==> access_service_name(access_service_utf8((#[trigger] services@[i]).0)),
        decreases services.len() - index,
    ))]
    while index < services.len() {
        if !scope_service_name_valid(services[index].as_str()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!access_service_name(access_service_utf8(services@[index as int].0)));
                assert(!scope_service_ids_allowed(services@));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(access_service_name(access_service_utf8(services@[index as int].0)));
        }
        index += 1;
    }
    true
}
