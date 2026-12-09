//! Compatibility adapter from fetched bodies to pure text policy.
use super::{body::FetchedBody, cache::Weighted};
pub use cmaeg_media::media::text::{
    excerpt, normalize, TextDocument, TextError, EXCERPT_BYTES, EXCERPT_READ_LIMIT, PAGE_BYTES,
    TEXT_READ_LIMIT,
};

impl Weighted for TextDocument {
    fn weight(&self) -> u64 {
        self.byte_len()
    }
}

pub fn decode(body: &FetchedBody) -> Result<TextDocument, TextError> {
    cmaeg_media::media::text::decode(body.bytes.as_ref(), body.truncated)
}
