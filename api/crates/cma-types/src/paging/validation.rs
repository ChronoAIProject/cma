use super::MAX_PAGE_SIZE;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PageError {
    Limit,
    Cursor,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DirectoryError {
    Page(PageError),
    Text,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures page_result(limit, cursor, r)))]
pub fn page(limit: u32, cursor: Option<&[u8]>) -> Result<(u32, Option<&[u8]>), PageError> {
    if !(1..=MAX_PAGE_SIZE).contains(&limit) {
        return Err(PageError::Limit);
    }
    if let Some(value) = cursor {
        if value.is_empty() {
            return Err(PageError::Cursor);
        }
    }
    Ok((limit, cursor))
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures directory_result(limit, cursor, text, r)))]
pub fn directory(
    limit: u32,
    cursor: Option<&[u8]>,
    text: Option<(usize, usize)>,
) -> Result<(), DirectoryError> {
    if let Err(error) = page(limit, cursor) {
        return Err(DirectoryError::Page(error));
    }
    if let Some((bytes, trimmed)) = text {
        if trimmed == 0 || bytes > 128 {
            return Err(DirectoryError::Text);
        }
    }
    Ok(())
}
