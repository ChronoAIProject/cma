use super::super::schema::DOCUMENT_SCHEMA_VERSION;
use super::*;

pub(super) use cma_account::receipts::{
    active_hash, date, key_hash, recover_subject_hash, request_keys,
};

pub(super) fn record_document(
    record: &AccountDeletion,
    keys: &[String],
) -> Result<Document, AccountDeletionError> {
    cma_account::receipts::record_document(record, keys, DOCUMENT_SCHEMA_VERSION)
}

pub(in crate::store) fn read_record(
    document: Document,
) -> Result<AccountDeletion, AccountDeletionError> {
    cma_account::receipts::read_record(document, DOCUMENT_SCHEMA_VERSION)
}
