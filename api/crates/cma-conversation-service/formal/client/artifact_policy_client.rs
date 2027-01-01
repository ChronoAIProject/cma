use cma_conversation_service::media_continuations::artifact_policy::*;

verus! {

pub fn lowercase_alphabet_does_not_accept_uppercase() {
    let lower = [b'a', b'0'];
    let upper = [b'A', b'0'];
    let slash = [b'a', b'/'];
    let digest = media_alphabet_matches(&lower, MediaAlphabet::Digest);
    let wrong_digest = media_alphabet_matches(&upper, MediaAlphabet::Digest);
    let filename = media_alphabet_matches(&upper, MediaAlphabet::Filename);
    let wrong_mime = media_alphabet_matches(&slash, MediaAlphabet::MimeToken);
    assert(digest && !wrong_digest && filename && !wrong_mime); // checks media_alphabet_rule with lowercase_alphabet_does_not_accept_uppercase in artifact_policy_preserves_format_and_derived_text_limits
}

pub fn media_digest_is_exactly_sixty_four_bytes(input: &[u8]) {
    let actual = media_digest_format(input);
    let exact = media_digest_format(&[b'a'; 64]);
    let short = media_digest_format(&[b'a'; 63]);
    assert((actual ==> input@.len() == 64) && exact && !short); // checks media_digest_format_rule with media_digest_is_exactly_sixty_four_bytes in artifact_policy_preserves_format_and_derived_text_limits
}

pub fn original_descriptor_requires_equal_hashes(fields: ArtifactSyntax) {
    let result = artifact_syntax_valid(fields);
    let digest = [b'a'; 64];
    let different = [b'b'; 64];
    let name = [b'a'];
    let kind = [b'a'];
    let subtype = [b'w'];
    let exact = ArtifactSyntax {
        attachment_index: 1,
        is_original: true,
        content_digest: &digest,
        source_digest: &digest,
        text_digest: None,
        name: &name,
        size_bytes: 20_971_520,
        mime_bytes: 3,
        mime_parts: Some((&kind, &subtype)),
    };
    let wrong = ArtifactSyntax { source_digest: &different, ..exact };
    let valid = artifact_syntax_valid(exact);
    let invalid = artifact_syntax_valid(wrong);
    proof {
        assert(digest@.len() == 64);
        assert(different@.len() == 64);
        assert(forall|i: int| 0 <= i < 64 ==> #[trigger] digest@[i] == b'a');
        assert(forall|i: int| 0 <= i < 64 ==> #[trigger] different@[i] == b'b');
        assert(different@[0] != digest@[0]);
        assert(!different@.is_prefix_of(digest@));
    }
    assert((result ==> fields.attachment_index < 32 && fields.size_bytes <= 20_971_520) && valid && !invalid); // checks artifact_syntax_rule with original_descriptor_requires_equal_hashes in artifact_policy_preserves_format_and_derived_text_limits
}

pub fn derived_text_stops_after_sixty_four_kib() {
    let empty_original = derived_text_action(true, true, false, 0);
    let text_on_original = derived_text_action(true, false, true, 3);
    let last = derived_text_action(false, false, true, 65_536);
    let oversized = derived_text_action(false, false, true, 65_537);
    let blank = derived_text_action(false, false, false, 5);
    assert(empty_original is AcceptOriginal && text_on_original is Invalid && last is VerifyDerivedDigest && oversized is Invalid && blank is Invalid); // checks derived_text_action_rule with derived_text_stops_after_sixty_four_kib in artifact_policy_preserves_format_and_derived_text_limits
}

pub fn attachment_path_refuses_dot_segments() {
    let root = [47, 104, 111, 109, 101, 47, 97, 116, 116, 97, 99, 104, 109, 101, 110, 116, 115, 47];
    let dot = [47, 104, 111, 109, 101, 47, 97, 116, 116, 97, 99, 104, 109, 101, 110, 116, 115, 47, 46, 46, 47, 97];
    let outside = [47, 104, 111, 109, 101, 47, 97, 116, 116, 97, 99, 104, 109, 101, 110, 116, 47, 97];
    let good = attachment_path_is_valid(&root);
    let bad = attachment_path_is_valid(&dot);
    let wrong_root = attachment_path_is_valid(&outside);
    proof {
        let required_prefix = seq![47, 104, 111, 109, 101, 47, 97, 116, 116, 97, 99, 104, 109, 101, 110, 116, 115, 47];
        assert(root@ =~= required_prefix);
        assert forall|i: int| 0 <= i < root@.len() implies !#[trigger] forbidden_path_position(root@, i) by {
            assert(47 <= root@[i] <= 116);
        }
        assert(forbidden_path_position(dot@, 18));
        assert(outside@[16] == b'/' && required_prefix[16] == b's');
        assert(!required_prefix.is_prefix_of(outside@));
    }
    assert(good && !bad && !wrong_root); // checks attachment_path_syntax_rule with attachment_path_refuses_dot_segments in artifact_policy_preserves_format_and_derived_text_limits
}

pub fn path_position_distinguishes_dots_and_control_bytes() {
    let dot = attachment_path_position_is_forbidden(&[b'/', b'.', b'.', b'/', b'a'], 1);
    let within_name = attachment_path_position_is_forbidden(&[b'/', b'.', b'.', b'a'], 1);
    let unicode_control = attachment_path_position_is_forbidden(&[b'/', 0xc2, 0x85, b'a'], 1);
    assert(dot && !within_name && unicode_control); // checks path_position_rule with path_position_distinguishes_dots_and_control_bytes in artifact_policy_preserves_format_and_derived_text_limits
}

pub fn text_labels_keep_their_wire_spelling() {
    let original = supplement_label(MediaContinuationKind::Original);
    let transcript = supplement_label(MediaContinuationKind::Transcript);
    let excerpt = supplement_label(MediaContinuationKind::TextExcerpt);
    proof {
        reveal_strlit("original"); reveal_strlit("transcript"); reveal_strlit("text_excerpt");
        reveal_strlit(""); reveal_strlit("\n\nTranscript:\n"); reveal_strlit("\n\nText excerpt:\n");
    }
    assert(original@ == ""@ && transcript@ == "\n\nTranscript:\n"@ && excerpt@ == "\n\nText excerpt:\n"@); // checks supplement_label_rule with text_labels_keep_their_wire_spelling in artifact_policy_preserves_format_and_derived_text_limits
}

pub fn supplement_keeps_fields_and_text_in_order(
    name: &str, path: &str, media_type: &str, size: &str, source_digest: &str, derived_text: &str,
) {
    let rendered = render_supplement(SupplementRender {
        kind: MediaContinuationKind::Transcript, name, path, media_type, size, source_digest, derived_text,
    });
    let ghost expected = "Attachment available: "@ + name@ + "\nPath: "@ + path@
        + "\nMedia type: "@ + media_type@ + "\nSize: "@ + size@
        + " bytes\nSource SHA-256: "@ + source_digest@ + "\n\nTranscript:\n"@ + derived_text@;
    assert(rendered@ =~= expected); // checks render_supplement_rule with supplement_keeps_fields_and_text_in_order in rendered_supplement_keeps_the_original_byte_order
}

} // verus!
