use cma_sandbox_domain::{
    access_service_byte, access_service_name, access_service_selection_result,
    access_service_selection_valid, access_service_utf8, validate_access_services,
};

verus! {

pub fn check_access_service_selection(accepted: &[String], forbidden: &[String])
    requires
        accepted.len() == 1,
        forbidden.len() == 1,
        vstd::utf8::encode_utf8(accepted@[0]@) == seq![b'A'],
        vstd::utf8::encode_utf8(forbidden@[0]@) == seq![b'/'],
{
    assert(access_service_selection_valid(accepted@)) by {
        assert(accepted@.len() == 1);
        assert(access_service_name(access_service_utf8(accepted@[0])));
        assert forall|i: int| 0 <= i < accepted@.len() implies
            access_service_name(access_service_utf8(#[trigger] accepted@[i])) by {
            assert(i == 0);
        };
    };
    assert(!access_service_selection_valid(forbidden@)) by {
        assert(forbidden@.len() == 1);
        let bytes = access_service_utf8(forbidden@[0]);
        assert(bytes.len() == 1);
        assert(bytes[0] == b'/');
        assert(!access_service_byte(bytes[0]));
        assert(!access_service_name(bytes)) by {
            if access_service_name(bytes) {
                assert(access_service_byte(bytes[0]));
            }
        };
    };

    let got = validate_access_services(accepted, 17u8);
    assert(access_service_selection_result(accepted@, 17u8, got));
    assert(got is Ok);
    let got = validate_access_services(forbidden, 17u8);
    assert(access_service_selection_result(forbidden@, 17u8, got));
    assert(got is Err && got->Err_0 == 17u8); // checks access_service_selection_result with check_access_service_selection in access_services_cases::access_service_selection_bounds
    let got = validate_access_services(&[], 17u8);
    assert(got is Err && got->Err_0 == 17u8);
}

proof fn compare_name_rules(bytes: Seq<u8>)
    ensures access_service_name(bytes) == (
        1 <= bytes.len() <= 128 && forall|j: int| 0 <= j < bytes.len() ==> {
            let byte = #[trigger] bytes[j];
            b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
                || byte == b'-' || byte == b'_'
        }
    ),
{
    assert forall|j: int| 0 <= j < bytes.len() implies
        (#[trigger] access_service_byte(bytes[j])) == (
            b'A' <= bytes[j] <= b'Z' || b'a' <= bytes[j] <= b'z' || b'0' <= bytes[j] <= b'9'
                || bytes[j] == b'-' || bytes[j] == b'_'
        ) by {};
}

pub fn check_access_service_selection_shape(names: &[String], invalid: u8) {
    let result = validate_access_services(names, invalid);
    let ghost in_bounds = 1 <= names.len() <= 32;
    let ghost all_names_allowed = forall|i: int| 0 <= i < names.len() ==> {
        let name = vstd::utf8::encode_utf8((#[trigger] names@[i])@);
        1 <= name.len() <= 128
            && forall|j: int| 0 <= j < name.len() ==> {
                let byte = #[trigger] name[j];
                b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
                    || byte == b'-' || byte == b'_'
            }
    };
    assert(access_service_selection_valid(names@) == (in_bounds && all_names_allowed)) by {
        assert(names@.len() == names.len());
        assert forall|i: int| 0 <= i < names@.len() implies
            access_service_name(access_service_utf8(#[trigger] names@[i])) == {
                let bytes = vstd::utf8::encode_utf8(names@[i]@);
                1 <= bytes.len() <= 128
                    && forall|j: int| 0 <= j < bytes.len() ==> {
                        let byte = #[trigger] bytes[j];
                        b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
                            || byte == b'-' || byte == b'_'
                    }
            } by {
            compare_name_rules(vstd::utf8::encode_utf8(names@[i]@));
        };
    };
    assert(access_service_selection_result(names@, invalid, result));
    assert((result is Ok) == (in_bounds && all_names_allowed));
    assert(result is Ok || (result is Err && result->Err_0 == invalid));
}

}
