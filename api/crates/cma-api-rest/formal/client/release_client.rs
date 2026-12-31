use cma_api_rest::release_rules::*;
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_share_identifier(value: &str) {
    let result = share_identifier(value);
    assert(value.spec_bytes().len() > 128 ==> !result); // checks share_identifier_rule with release_client::check_share_identifier in revocation_keeps_share_identity_and_revision_bounds
    proof {
        reveal_strlit("x");
        reveal_strlit("");
        assert("x"@ =~= seq!['x']);
        is_ascii_spec_bytes("x");
        assert("x".spec_bytes() =~= seq![b'x']);
        assert(exists|i: int| 0 <= i < "x"@.len() && !(#[trigger] "x"@[i]).is_whitespace()) by {
            assert(!"x"@[0].is_whitespace());
        }
    }
    let accepted = share_identifier("x");
    let refused = share_identifier("");
    assert(accepted && !refused);
}

pub fn check_revocation_admission(service: Option<u8>, share: &str, revision: u64) {
    let result = revocation_admission(service, share, revision);
    assert(revision == 0 ==> result == Err(RevocationAdmissionError::Invalid)); // checks revocation_admission_rule with release_client::check_revocation_admission in revocation_keeps_share_identity_and_revision_bounds
    assert(result is Ok ==> service == Some(result->Ok_0) && revision <= 9223372036854775807);
    proof {
        reveal_strlit("x");
        assert("x"@ =~= seq!['x']);
        is_ascii_spec_bytes("x");
        assert("x".spec_bytes() =~= seq![b'x']);
        assert(exists|i: int| 0 <= i < "x"@.len() && !(#[trigger] "x"@[i]).is_whitespace()) by {
            assert(!"x"@[0].is_whitespace());
        }
    }
    let accepted = revocation_admission(Some(7u8), "x", 9223372036854775807);
    let refused = revocation_admission(None::<u8>, "x", 9223372036854775808);
    assert(accepted == Ok(7) && refused == Err(RevocationAdmissionError::Invalid));
}

pub fn check_revocation_link(operation: &[u8]) {
    let result = revocation_link_allowed(operation);
    assert(result ==> operation@.len() == 64); // checks revocation_link_rule with release_client::check_revocation_link in revocation_keeps_share_identity_and_revision_bounds
    let accepted = revocation_link_allowed(&[b'A'; 64]);
    let short = revocation_link_allowed(&[b'a'; 63]);
    assert(accepted && !short);
}

pub fn check_export_query(authority: Option<u8>, query: Result<u16, u8>) {
    let result = export_query(authority, query);
    assert(authority.is_none() ==> result == Err(ExportAdmissionError::OwnerSessionRequired)); // checks export_admission_rule with release_client::check_export_query in export_requires_owner_evidence_and_exact_page_window
    assert(result is Ok ==> authority == Some(result->Ok_0.0) && query == Ok(result->Ok_0.1));
    let accepted = export_query(Some(7u8), Ok::<u16,u8>(257));
    let refused = export_query(None::<u8>, Err::<u16,u8>(5));
    assert(accepted == Ok((7, 257)) && refused == Err(ExportAdmissionError::OwnerSessionRequired));
}

pub fn check_export_cursor(cursor: Option<&[u8]>) {
    let result = export_cursor_allowed(cursor);
    assert(cursor.is_some() && cursor.unwrap()@.len() == 0 ==> !result); // checks export_cursor_rule with release_client::check_export_cursor in export_requires_owner_evidence_and_exact_page_window
    assert(cursor.is_none() ==> result);
    let accepted = export_cursor_allowed(Some(&[b'A', b'-', b'_']));
    let refused = export_cursor_allowed(Some(&[b'/']));
    assert(accepted && !refused);
}

pub fn check_export_window(turn: Option<u64>, after: Option<u64>, through: Option<u64>) {
    let got = export_window(turn, after, through);
    assert(got.is_some() ==> got.unwrap().1 == after.unwrap()); // checks export_window_rule with release_client::check_export_window in export_requires_owner_evidence_and_exact_page_window
    assert(through.is_none() ==> got.is_none());
    let accepted = export_window(Some(5), Some(17), Some(23));
    let refused = export_window(Some(5), None, Some(23));
    assert(accepted == Some((5u64, 17u64, 23u64)) && refused.is_none());
}

pub fn check_export_append(written: usize, new: usize) {
    let got = export_append_allowed(written, new);
    assert(got <==> written as int + new as int <= 1048576); // checks export_append_rule with release_client::check_export_append in export_requires_owner_evidence_and_exact_page_window
    let accepted = export_append_allowed(1048575, 1);
    let refused = export_append_allowed(1048575, 2);
    assert(accepted && !refused);
}

pub fn check_revocation_parts(body: Result<u16,u8>, key: Result<u8,u8>) {
    let got = revocation_parts(body, key);
    assert(body is Err ==> got == Err(RevocationPartsError::Body(body->Err_0))); // checks revocation_parts_rule with release_client::check_revocation_parts in revocation_keeps_share_identity_and_revision_bounds
    assert(body is Ok && key is Err ==> got == Err(RevocationPartsError::Key(key->Err_0)));
    let accepted = revocation_parts(Ok::<u16,u8>(258), Ok::<u8,u8>(9));
    let refused = revocation_parts(Err::<u16,u8>(7), Err::<u8,u8>(9));
    assert(accepted == Ok((258,9)) && refused == Err(RevocationPartsError::Body(7)));
}

pub fn check_share_action(share: u16, mode: Option<u8>) {
    let got = share_action(share, mode);
    assert(mode.is_none() ==> got == ShareAction::Revoke(share)); // checks share_action_rule with release_client::check_share_action in revocation_keeps_share_identity_and_revision_bounds
    assert(mode.is_some() ==> got == ShareAction::SetMode(share, mode.unwrap()));
    let revoke = share_action(258u16, None::<u8>);
    let change = share_action(259u16, Some(3u8));
    assert(revoke == ShareAction::Revoke(258) && change == ShareAction::SetMode(259,3));
}

pub fn check_transcript_request(agent: &str) {
    let got = export_transcript_request(agent, None, None, None, None, None);
    assert(got.is_some() ==> got.unwrap().limit == 32); // checks transcript_request_rule with release_client::check_transcript_request in export_requires_owner_evidence_and_exact_page_window
    proof {
        reveal_strlit("abc");
        reveal_strlit("xyz");
        assert("abc"@ =~= seq!['a', 'b', 'c']);
        is_ascii_spec_bytes("abc");
        assert("abc".spec_bytes() =~= seq![b'a', b'b', b'c']);
        assert forall|i: int| 0 <= i < 3 implies b'a' <= #[trigger] "abc".spec_bytes()[i] <= b'c' by {
            assert(i == 0 || i == 1 || i == 2);
        }
    }
    let accepted = export_transcript_request("abc", Some("abc"), Some(5), Some(7), Some(11), Some(13));
    let refused = export_transcript_request("abc", Some("xyz"), Some(5), Some(7), Some(11), Some(13));
    assert(accepted == Some(ExportTranscriptWindow { turn: Some(5), after: Some(7), through: Some(11), limit: 13 }));
    assert(refused.is_none());
}

}
