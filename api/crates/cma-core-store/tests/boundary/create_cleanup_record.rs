use cma_core_store::create_rollback::cleanup_record::*;

#[test]
fn cleanup_document_preserves_the_original_field_shape() {
    let document = 7_u8;
    assert!(std::ptr::eq(
        cleanup_document(CleanupField::Document(&document)).unwrap(),
        &document
    ));
    assert_eq!(
        cleanup_document::<u8>(CleanupField::Missing),
        Err(CleanupFieldRefusal::Missing)
    );
    assert_eq!(
        cleanup_document::<u8>(CleanupField::WrongType),
        Err(CleanupFieldRefusal::WrongType)
    );
}
