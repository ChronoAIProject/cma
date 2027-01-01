//! Lexical and length rules for a retained media artifact.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("artifact_policy_spec.rs");

use super::protocol::MediaContinuationKind;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MediaAlphabet {
    Digest,
    Filename,
    MimeToken,
}

// Rule — Each media component accepts exactly the bytes from its registered ASCII alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_alphabet_rule(bytes@, alphabet, result)))]
pub fn media_alphabet_matches(bytes: &[u8], alphabet: MediaAlphabet) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= bytes.len(), forall|i: int| 0 <= i < index ==> media_byte_allowed(alphabet, #[trigger] bytes@[i]), decreases bytes.len() - index))]
    while index < bytes.len() {
        let byte = bytes[index];
        let allowed = match alphabet {
            MediaAlphabet::Digest => byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'),
            MediaAlphabet::Filename => {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
            }
            MediaAlphabet::MimeToken => {
                byte.is_ascii_alphanumeric()
                    || matches!(
                        byte,
                        b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-'
                    )
            }
        };
        if !allowed {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A source or content digest contains exactly 64 lowercase hexadecimal characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_digest_format_rule(bytes@, result)))]
pub fn media_digest_format(bytes: &[u8]) -> bool {
    bytes.len() == 64 && media_alphabet_matches(bytes, MediaAlphabet::Digest)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactSyntax<'a> {
    pub attachment_index: u8,
    pub is_original: bool,
    pub content_digest: &'a [u8],
    pub source_digest: &'a [u8],
    pub text_digest: Option<&'a [u8]>,
    pub name: &'a [u8],
    pub size_bytes: u64,
    pub mime_bytes: usize,
    pub mime_parts: Option<(&'a [u8], &'a [u8])>,
}

// Rule — Accept exactly a bounded descriptor with a safe filename, MIME type and matching original hashes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_syntax_rule(&fields, result)))]
pub fn artifact_syntax_valid(fields: ArtifactSyntax<'_>) -> bool {
    if fields.attachment_index >= 32
        || fields.size_bytes > 20 * 1024 * 1024
        || !media_digest_format(fields.content_digest)
        || !media_digest_format(fields.source_digest)
    {
        return false;
    }
    if let Some(digest) = fields.text_digest {
        if !media_digest_format(digest) {
            return false;
        }
    }
    if fields.name.is_empty()
        || fields.name.len() > 120
        || fields.name[0] == b'.'
        || !media_alphabet_matches(fields.name, MediaAlphabet::Filename)
    {
        return false;
    }
    let Some((kind, subtype)) = fields.mime_parts else {
        return false;
    };
    if fields.mime_bytes > 127
        || kind.is_empty()
        || subtype.is_empty()
        || !media_alphabet_matches(kind, MediaAlphabet::MimeToken)
        || !media_alphabet_matches(subtype, MediaAlphabet::MimeToken)
    {
        return false;
    }
    !fields.is_original || fields.content_digest.starts_with(fields.source_digest)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DerivedTextAction {
    Invalid,
    AcceptOriginal,
    VerifyDerivedDigest,
}

// Rule — Original artifacts carry no derived text; derived artifacts require nonblank bounded text before checking its digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures derived_text_action_rule(original, empty, nonblank, bytes, result)))]
pub fn derived_text_action(
    original: bool,
    empty: bool,
    nonblank: bool,
    bytes: usize,
) -> DerivedTextAction {
    match (original, empty, nonblank) {
        (true, true, _) => DerivedTextAction::AcceptOriginal,
        (false, _, true) if bytes <= 64 * 1024 => DerivedTextAction::VerifyDerivedDigest,
        _ => DerivedTextAction::Invalid,
    }
}

// Rule — A rendered path stays under the attachment prefix, fits in 1024 UTF-8 bytes and has no control or dot component.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_path_syntax_rule(path@, result)))]
pub fn attachment_path_is_valid(path: &[u8]) -> bool {
    let prefix = [
        b'/', b'h', b'o', b'm', b'e', b'/', b'a', b't', b't', b'a', b'c', b'h', b'm', b'e', b'n',
        b't', b's', b'/',
    ];
    if path.len() > 1024 || !path.starts_with(&prefix) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= path.len(),
            forall|i: int| 0 <= i < index ==> !#[trigger] forbidden_path_position(path@, i),
        decreases path.len() - index
    ))]
    while index < path.len() {
        if attachment_path_position_is_forbidden(path, index) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A control byte or a complete dot component is forbidden at the visited position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures path_position_rule(path@, index as int, result)))]
pub fn attachment_path_position_is_forbidden(path: &[u8], index: usize) -> bool {
    if index >= path.len() {
        return false;
    }
    let byte = path[index];
    let remaining = path.len() - index;
    // Rust strings are valid UTF-8. U+0080 through U+009F are encoded as
    // C2 followed by 80–9F. All other Unicode control characters are ASCII.
    if byte < 0x20
        || byte == 0x7f
        || (byte == 0xc2 && remaining > 1 && matches!(path[index + 1], 0x80..=0x9f))
    {
        return true;
    }
    if byte != b'.' || (index != 0 && path[index - 1] != b'/') {
        return false;
    }
    remaining == 1
        || path[index + 1] == b'/'
        || (path[index + 1] == b'.' && (remaining == 2 || path[index + 2] == b'/'))
}

// Rule — The canonical text suffix identifies a transcript or text excerpt and leaves an original attachment unlabeled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supplement_label_rule(kind, result)))]
pub fn supplement_label(kind: MediaContinuationKind) -> &'static str {
    match kind {
        MediaContinuationKind::Original => "",
        MediaContinuationKind::Transcript => "\n\nTranscript:\n",
        MediaContinuationKind::TextExcerpt => "\n\nText excerpt:\n",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SupplementRender<'a> {
    pub kind: MediaContinuationKind,
    pub name: &'a str,
    pub path: &'a str,
    pub media_type: &'a str,
    pub size: &'a str,
    pub source_digest: &'a str,
    pub derived_text: &'a str,
}

// Rule — Put the original file facts and the kind-specific suffix in the existing display order.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures render_supplement_rule(&input, &text)))]
pub fn render_supplement(input: SupplementRender<'_>) -> String {
    let mut text = "Attachment available: ".to_string();
    text.push_str(input.name);
    text.push_str("\nPath: ");
    text.push_str(input.path);
    text.push_str("\nMedia type: ");
    text.push_str(input.media_type);
    text.push_str("\nSize: ");
    text.push_str(input.size);
    text.push_str(" bytes\nSource SHA-256: ");
    text.push_str(input.source_digest);
    text.push_str(supplement_label(input.kind));
    text.push_str(input.derived_text);
    text
}
