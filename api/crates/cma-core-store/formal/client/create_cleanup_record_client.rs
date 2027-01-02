use cma_core_store::create_rollback::cleanup_record::*;
use vstd::prelude::*;

verus! {

pub fn check_cleanup_document(field: CleanupField<u8>) {
    let ghost was_missing = field is Missing;
    let ghost wrong_type = field is WrongType;
    let retained = cleanup_document(field);
    assert(wrong_type ==> (retained matches Err(CleanupFieldRefusal::WrongType))); // checks cleanup_document_result with check_cleanup_document in create_cleanup_record::cleanup_document_preserves_the_original_field_shape
    assert(was_missing ==> (retained matches Err(CleanupFieldRefusal::Missing)));
}

}
