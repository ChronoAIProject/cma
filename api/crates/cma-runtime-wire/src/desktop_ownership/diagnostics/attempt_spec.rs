use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn desktop_attempt_text_rule(first: Option<&str>, repeated: bool) -> Option<&str> {
    if !repeated && first.is_some() && first.unwrap().spec_bytes().len() == 36 {
        first
    } else {
        None
    }
}

pub open spec fn desktop_attempt_value_rule<T>(attempt: T, version: usize) -> Option<T> {
    if version == 4 { Some(attempt) } else { None }
}

}
