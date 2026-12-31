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
        let name = names[next_name].as_str();
        let bytes = name.as_bytes();
        let accepted = !bytes.is_empty()
            && bytes.len() <= 128
            && bytes.iter().all(
                #[cfg_attr(verus_keep_ghost, verus_spec(result: bool =>
                    ensures result == access_service_byte(*byte),
                ))]
                |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'),
            );
        if !accepted {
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
