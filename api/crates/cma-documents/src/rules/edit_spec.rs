verus! {
pub open spec fn receipt_write_result(
    key: String,
    fingerprint: String,
    outcome: DocumentMutation,
    result: (String, DocumentReceipt),
) -> bool {
    result.0@ == key@
        && result.1.fingerprint@ == fingerprint@
        && result.1.outcome == outcome
}

pub open spec fn update_title_result(
    update: &UpdateDocument,
    lowercase: String,
    old_title: &String,
    old_search: &String,
    new_title: &String,
    new_search: &String,
) -> bool {
    match update.title {
        Some(requested) => new_title@ == requested@ && new_search@ == lowercase@,
        None => new_title@ == old_title@ && new_search@ == old_search@,
    }
}
}
