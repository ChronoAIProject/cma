verus! {

pub open spec fn browser_admission_rule<T, E>(check: Result<T, E>, result: BrowserAdmission) -> bool {
    &&& ((result is Accept) <==> check.is_ok())
    &&& (result is Limited ==> result->Limited_0 == "1")
}

}
