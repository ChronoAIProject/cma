verus! {

pub open spec fn custody_generation_conflict_rule(status: u16, conflict: bool) -> bool {
    conflict == (status == 412)
}

pub open spec fn custody_upload_authority_rule(
    operation: &str, expected: &str, writer: bool, allowed: bool,
) -> bool {
    allowed == (operation@ == expected@ && writer)
}

pub open spec fn custody_http_success_rule(status: u16, success: bool) -> bool {
    success <==> 200 <= status < 300
}

pub open spec fn custody_upload_disposition_rule<T>(
    reply: Option<(u16, T)>, result: CustodyUploadDisposition<T>,
) -> bool {
    match reply {
        None => result is Reconcile,
        Some((status, body)) => {
            if 200 <= status < 300 || status == 412 {
                match result {
                    CustodyUploadDisposition::BoundThenReconcile(actual) => actual == body,
                    _ => false,
                }
            } else {
                result is Refuse
            }
        }
    }
}

}
