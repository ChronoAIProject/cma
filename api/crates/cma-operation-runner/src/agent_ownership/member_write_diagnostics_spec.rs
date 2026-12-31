use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn member_command_outcome_result(error: Option<Option<i32>>, result: &str) -> bool {
    &&& (result@ == "ok"@ <==> error is None)
    &&& (result@ == "write_conflict"@ <==> error == Some(Some(112)))
    &&& (result@ == "driver_error"@ <==> error is Some && error != Some(Some(112)))
}

pub open spec fn member_command_deadline_result(finished: bool, result: &str) -> bool {
    finished && result@ == "deadline"@
}

pub open spec fn unfinished_member_command_result(finished: bool, result: bool) -> bool {
    result <==> !finished
}

}
