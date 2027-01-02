verus! {

pub open spec fn cleanup_document_result<T>(
    field: CleanupField<T>, result: Result<T, CleanupFieldRefusal>,
) -> bool {
    match result {
        Ok(retained) => field matches CleanupField::Document(original) && retained == original,
        Err(CleanupFieldRefusal::Missing) => field is Missing,
        Err(CleanupFieldRefusal::WrongType) => field is WrongType,
    }
}

}
