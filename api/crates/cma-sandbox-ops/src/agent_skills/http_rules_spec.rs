verus! {

pub open spec fn ornn_status_rule(code: u16, result: OrnnStatus) -> bool {
    let successful = 200 <= code < 300;
    let absent = code == 403 || code == 404;
    let unavailable = 500 <= code < 600 || code == 401 || code == 408 || code == 429;
    (result is Success <==> successful)
        && (result is Absent <==> absent)
        && (result is Unavailable <==> unavailable)
        && (result is Invalid <==> !(successful || absent || unavailable))
}

}
