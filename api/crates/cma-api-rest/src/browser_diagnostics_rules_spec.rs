verus! {

pub open spec fn browser_admission_rule<T, E>(check: Result<T, E>, result: BrowserAdmission) -> bool {
    &&& ((result is Accept) <==> check.is_ok())
    &&& (if let BrowserAdmission::Limited(retry_after) = result { retry_after == "1" } else { true })
}

}
