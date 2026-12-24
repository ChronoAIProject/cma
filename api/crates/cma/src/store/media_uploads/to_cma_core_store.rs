//! Definitions that move to `cma-core-store`.

use super::*;

pub(super) fn read(row: &Document) -> Result<MediaUploadRecord, Error> {
    let record: MediaUploadRecord = read_record(row).map_err(|_| Error::Unavailable)?;
    record.validate()?;
    if row.get_str("_id").ok() != Some(&record.id) {
        return Err(Error::Unavailable);
    }
    Ok(record)
}
