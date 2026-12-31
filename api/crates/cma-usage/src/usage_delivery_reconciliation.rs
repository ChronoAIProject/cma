//! Cursor evidence checks and delivery retry timing.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_delivery_reconciliation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorInspectionError {
    Unavailable,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    cursor_digest_reads_rule(contiguous, validated, head, validated_head, result),
))]
pub fn cursor_digest_reads<'a>(
    contiguous: u64,
    validated: u64,
    head: Option<&'a str>,
    validated_head: Option<&'a str>,
) -> (Option<(u64, &'a str)>, Option<(u64, &'a str)>) {
    (
        match head {
            Some(digest) => Some((contiguous, digest)),
            None => None,
        },
        match validated_head {
            Some(digest) => Some((validated, digest)),
            None => None,
        },
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    check_cursor_digest_rule(expected, retained, result),
))]
pub fn check_cursor_digest(
    expected: &str,
    retained: Option<&str>,
) -> Result<(), CursorInspectionError> {
    match retained {
        Some(digest) if digest == expected => Ok(()),
        _ => Err(CursorInspectionError::Conflict),
    }
}

// formal: core — std::future::Future supplies each retained digest requested by cursor_digest_reads. check_cursor_digest returns the first conflict. | usage_delivery_reconciliation::check_cursor_digest
pub async fn inspect_cursor_digests<F, Fut>(
    contiguous: u64,
    validated: u64,
    head: Option<&str>,
    validated_head: Option<&str>,
    mut event_digest: F,
) -> Result<(), CursorInspectionError>
where
    F: FnMut(u64) -> Fut,
    Fut: std::future::Future<Output = Result<Option<String>, CursorInspectionError>>,
{
    let (head, validated_head) = cursor_digest_reads(contiguous, validated, head, validated_head);
    for (sequence, digest) in [head, validated_head].into_iter().flatten() {
        let retained = event_digest(sequence).await?;
        check_cursor_digest(digest, retained.as_deref())?;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delivery_retry_seconds_rule(generation, retry_after, jitter, result),
))]
pub fn retry_seconds(generation: i64, retry_after: Option<u64>, jitter: u8) -> u64 {
    let base = match generation {
        1 => 5,
        2 => 10,
        3 => 20,
        4 => 40,
        5 => 80,
        6 => 160,
        7 => 320,
        8 => 640,
        _ => 1280,
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::arithmetic::power2::lemma2_to64();
    }
    (base + jitter as u64 % 5)
        .max(retry_after.unwrap_or(0))
        .min(3600)
}
