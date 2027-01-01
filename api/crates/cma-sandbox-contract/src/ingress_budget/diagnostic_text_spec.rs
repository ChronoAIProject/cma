verus! {

pub open spec fn diagnostic_count_rule(current: usize, chunk: usize, result: Option<usize>) -> bool {
    let bytes = current as int + chunk as int;
    if bytes <= usize::MAX as int {
        result matches Some(total) && total as int == bytes
    } else {
        result is None
    }
}

pub open spec fn diagnostic_fit_rule(
    length: usize,
    capacity: usize,
    chunk: usize,
    result: bool,
) -> bool {
    result <==> length as int + chunk as int <= capacity as int
}


pub open spec fn diagnostic_or_empty_rule<Error>(formatted: &Result<String, Error>, text: &String) -> bool {
    match formatted {
        Ok(original) => original@ == text@,
        Err(_) => text@.len() == 0,
    }
}

}
