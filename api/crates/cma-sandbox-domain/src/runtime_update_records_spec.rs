use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_runtime_version_rule(value: &str, valid: bool) -> bool {
    valid <==> (value.spec_bytes().len() <= 512
        && has_non_whitespace(value@) && !has_control(value@))
}

pub open spec fn has_control(text: Seq<char>) -> bool {
    exists|i: int| 0 <= i < text.len() && {
        let scalar = #[trigger] text[i];
        scalar <= '\u{1f}' || '\u{7f}' <= scalar <= '\u{9f}'
    }
}

pub open spec fn terminal_request_rule(completed: Option<&str>, failed: Option<&str>, result: bool) -> bool {
    result <==> completed is Some || failed is Some
}

pub open spec fn valid_optional_update_time(value: Option<&str>) -> bool {
    value is None || !cma_types::clock::utc_text_result(value->Some_0, None)
}

pub open spec fn valid_update_state_rule(
    checked: &str, version: &str, request: Option<UpdateObservation<'_>>, result: Result<(), SandboxModelError>,
) -> bool {
    if {
        &&& !cma_types::clock::utc_text_result(checked, None)
        &&& retained_runtime_version_rule(version, true)
        &&& request is None || {
            let row = request->Some_0;
            &&& retained_runtime_version_rule(row.target, true)
            &&& !cma_types::clock::utc_text_result(row.requested, None)
            &&& valid_optional_update_time(row.started)
            &&& valid_optional_update_time(row.completed)
            &&& valid_optional_update_time(row.failed)
            &&& row.completed is Some ==> row.started is Some && row.failed is None && row.failure is None
            &&& row.failed is Some ==> row.started is Some && row.completed is None && row.failure is Some
        }
    } {
        result is Ok
    } else {
        result == Err(SandboxModelError::InvalidValue { field: "sandbox.runtime_update" })
    }
}

}
