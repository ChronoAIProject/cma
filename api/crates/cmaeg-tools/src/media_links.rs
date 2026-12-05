/// The bytes of `2 * N` hex characters.
pub fn hex_bytes<const N: usize>(hex: &str) -> Option<[u8; N]> {
    if hex.len() != 2 * N {
        return None;
    }
    let mut bytes = [0_u8; N];
    for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

/// A file name safe in a `Content-Disposition` header and in a single-quoted
/// shell word: only `[A-Za-z0-9._-]`, at most 64 bytes, never starting with
/// `.` or `-`, and `attachment.bin` when nothing is left.
pub fn safe_name(filename: Option<&str>) -> String {
    let kept: String = filename
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(64)
        .collect();
    if kept.is_empty() {
        "attachment.bin".to_owned()
    } else if kept.starts_with(['.', '-']) {
        format!("attachment-{kept}")
    } else {
        kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names_keep_only_portable_characters() {
        assert_eq!(safe_name(Some("report.pdf")), "report.pdf");
        assert_eq!(
            safe_name(Some("../../etc/passwd")),
            "attachment-....etcpasswd"
        );
        assert_eq!(safe_name(Some("-rf")), "attachment--rf");
        assert_eq!(safe_name(Some(&"n".repeat(200))).len(), 64);
        assert_eq!(safe_name(Some("報告書")), "attachment.bin");
        assert_eq!(safe_name(None), "attachment.bin");
        assert_eq!(safe_name(Some("it's a \"name\"")), "itsaname");
    }

    #[test]
    fn hex_decodes_exactly_sized_input() {
        assert_eq!(hex_bytes::<2>("0aff"), Some([0x0a, 0xff]));
        assert_eq!(hex_bytes::<2>("0af"), None);
        assert_eq!(hex_bytes::<2>("0afg"), None);
    }
}
