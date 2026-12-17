use crate::ValidationError as Error;
use hmac::digest::KeyInit;
use hmac::{Hmac, Mac};
use sha2::Sha256;

pub fn verify_signature<'a>(
    signature: &str,
    body: &[u8],
    secrets: impl IntoIterator<Item = &'a [u8]>,
) -> Result<(), Error> {
    let hex = signature
        .strip_prefix("sha256=")
        .filter(|value| value.len() == 64)
        .ok_or(Error::Signature)?;
    let tag: Vec<u8> = hex
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).map_err(|_| Error::Signature)?;
            u8::from_str_radix(pair, 16).map_err(|_| Error::Signature)
        })
        .collect::<Result<_, _>>()?;
    if !secrets.into_iter().any(|secret| {
        let Ok(mut mac) = <Hmac<Sha256> as KeyInit>::new_from_slice(secret) else {
            return false;
        };
        mac.update(body);
        mac.verify_slice(&tag).is_ok()
    }) {
        return Err(Error::Signature);
    }
    Ok(())
}
