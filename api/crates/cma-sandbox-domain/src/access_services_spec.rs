verus! {

pub open spec fn access_service_byte(byte: u8) -> bool {
    (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57) || byte == 45 || byte == 95
}

pub open spec fn access_service_name(name: Seq<u8>) -> bool {
    1 <= name.len() <= 128
        && forall|i: int| 0 <= i < name.len() ==> access_service_byte(#[trigger] name[i])
}

pub open spec fn access_service_utf8(name: String) -> Seq<u8> {
    vstd::utf8::encode_utf8(name@)
}

pub open spec fn access_service_selection_valid(names: Seq<String>) -> bool {
    1 <= names.len() <= 32
        && forall|i: int| 0 <= i < names.len() ==> access_service_name(access_service_utf8(#[trigger] names[i]))
}

pub open spec fn access_service_selection_result<E>(
    names: Seq<String>, invalid: E, result: Result<(), E>,
) -> bool {
    let valid = access_service_selection_valid(names);
    match result {
        Ok(()) => valid,
        Err(error) => !valid && error == invalid,
    }
}

}
