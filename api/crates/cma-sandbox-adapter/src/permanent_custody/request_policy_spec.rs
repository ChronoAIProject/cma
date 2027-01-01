verus! {

pub open spec fn custody_bearer_text_rule(token: Seq<u8>, allowed: bool) -> bool {
    !allowed <==> (
        token.len() == 0 || (
            exists |i: int| 0 <= i < token.len()
                && (#[trigger] token[i] <= 0x20 || token[i] == 0x7f)
        )
    )
}

pub open spec fn custody_credential_path_rule<T>(
    writer: bool, write_path: Option<&T>, verify_path: &T, path: Option<&T>,
) -> bool {
    &&& writer ==> path == write_path
    &&& !writer ==> path == Some(verify_path)
}

pub open spec fn custody_upload_path_rule(upload: bool, prefix: Option<&str>) -> bool {
    match prefix {
        Some(segment) => upload && segment@ == "upload"@,
        None => !upload,
    }
}

pub open spec fn custody_request_payload_rule<T>(body: Option<T>, payload: Option<(&str, T)>) -> bool {
    match payload {
        Some((kind, content)) => kind@ == "application/octet-stream"@ && body == Some(content),
        None => body is None,
    }
}

pub open spec fn custody_generation_query_rule(generation: Option<&str>, query: Option<(&str, &str)>) -> bool {
    match query {
        Some((field, value)) => field@ == "generation"@ && generation == Some(value),
        None => generation is None,
    }
}

}
