verus! {

pub open spec fn media_byte_allowed(alphabet: MediaAlphabet, byte: u8) -> bool {
    let digit = 48 <= byte <= 57;
    let alpha = 65 <= byte <= 90 || 97 <= byte <= 122;
    match alphabet {
        MediaAlphabet::Digest => digit || 97 <= byte <= 102,
        MediaAlphabet::Filename => digit || alpha || byte == 46 || byte == 95 || byte == 45,
        MediaAlphabet::MimeToken => digit || alpha || byte == 33 || byte == 35 || byte == 36
            || byte == 38 || byte == 94 || byte == 95 || byte == 46 || byte == 43 || byte == 45,
    }
}

pub open spec fn media_alphabet_rule(bytes: Seq<u8>, alphabet: MediaAlphabet, result: bool) -> bool {
    result == (forall|i: int| 0 <= i < bytes.len() ==> media_byte_allowed(alphabet, #[trigger] bytes[i]))
}

pub open spec fn media_digest_format_rule(bytes: Seq<u8>, result: bool) -> bool {
    &&& result ==> bytes.len() == 64
    &&& result ==> media_alphabet_rule(bytes, MediaAlphabet::Digest, true)
    &&& bytes.len() == 64 && media_alphabet_rule(bytes, MediaAlphabet::Digest, true) ==> result
}

pub open spec fn artifact_syntax_rule(fields: &ArtifactSyntax, result: bool) -> bool {
    let content_hash = fields.content_digest@;
    let source_hash = fields.source_digest@;
    let hashes = media_digest_format_rule(content_hash, true) && media_digest_format_rule(source_hash, true)
        && match fields.text_digest {
            Some(text) => media_digest_format_rule(text@, true),
            None => true,
        };
    let path = 1 <= fields.name@.len() <= 120 && fields.name@[0] != 46
        && media_alphabet_rule(fields.name@, MediaAlphabet::Filename, true);
    let media_type = fields.mime_bytes <= 127 && match fields.mime_parts {
        Some((kind, subtype)) => kind@.len() > 0 && subtype@.len() > 0
            && media_alphabet_rule(kind@, MediaAlphabet::MimeToken, true)
            && media_alphabet_rule(subtype@, MediaAlphabet::MimeToken, true),
        None => false,
    };
    let bounded = fields.attachment_index < 32 && fields.size_bytes <= 20_971_520;
    let same_original = !fields.is_original || (content_hash.len() == source_hash.len()
        && source_hash.is_prefix_of(content_hash));
    &&& result ==> bounded && hashes && path && media_type
    &&& result ==> same_original
    &&& bounded && hashes && path && media_type && same_original ==> result
}

pub open spec fn derived_text_action_rule(original: bool, empty: bool, nonblank: bool, bytes: usize, result: DerivedTextAction) -> bool {
    let accepts_original = original && empty;
    let may_verify = !original && nonblank && bytes <= 65_536;
    &&& result is AcceptOriginal ==> accepts_original
    &&& result is VerifyDerivedDigest ==> may_verify
    &&& result is Invalid ==> !(accepts_original || may_verify)
}

pub open spec fn forbidden_path_position(path: Seq<u8>, i: int) -> bool {
    let byte = path[i];
    let ascii_control = byte < 32 || byte == 127;
    let unicode_control = byte == 194 && i + 1 < path.len() && 128 <= path[i+1] <= 159;
    let starts_component = i == 0 || path[i-1] == b'/';
    let one_dot = i + 1 == path.len() || path[i+1] == b'/';
    let two_dots = i + 1 < path.len() && path[i+1] == b'.'
        && (i + 2 == path.len() || path[i+2] == b'/');
    ascii_control || unicode_control || starts_component && byte == b'.' && (one_dot || two_dots)
}

pub open spec fn path_position_rule(path: Seq<u8>, index: int, result: bool) -> bool {
    result == (0 <= index < path.len() && forbidden_path_position(path, index))
}

pub open spec fn attachment_path_syntax_rule(path: Seq<u8>, result: bool) -> bool {
    let root = seq![b'/', b'h', b'o', b'm', b'e', b'/', b'a', b't', b't', b'a', b'c', b'h', b'm', b'e', b'n', b't', b's', b'/'];
    let under_root = root.is_prefix_of(path) && path.len() <= 1024;
    let safe = forall|i: int| 0 <= i < path.len() ==> !#[trigger] forbidden_path_position(path, i);
    &&& result ==> under_root
    &&& result ==> safe
    &&& under_root && safe ==> result
}

pub open spec fn supplement_label_rule(kind: MediaContinuationKind, result: &str) -> bool {
    &&& kind is Original ==> result@ == ""@
    &&& kind is Transcript ==> result@ == "\n\nTranscript:\n"@
    &&& kind is TextExcerpt ==> result@ == "\n\nText excerpt:\n"@
}

pub open spec fn render_supplement_rule(input: &SupplementRender, text: &String) -> bool {
    let header = "Attachment available: "@ + input.name@
        + "\nPath: "@ + input.path@
        + "\nMedia type: "@ + input.media_type@
        + "\nSize: "@ + input.size@
        + " bytes\nSource SHA-256: "@ + input.source_digest@;
    let label = match input.kind {
        MediaContinuationKind::Original => ""@,
        MediaContinuationKind::Transcript => "\n\nTranscript:\n"@,
        MediaContinuationKind::TextExcerpt => "\n\nText excerpt:\n"@,
    };
    text@ =~= header + label + input.derived_text@
}

} // verus!
