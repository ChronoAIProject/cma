use cma_api_rest::agent_file_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_file_route(path: Option<&str>, method: &str) {
    let result = file_route(path, method);
    assert((result is Upload) <==> path.is_some() && path.unwrap()@ == "/api/v1/agents/{id}/files"@ && method@ == "POST"@); // checks file_route_rule with agent_file_client::check_file_route in agent_file::file_route_admission_preserves_capacity_boundaries
    assert((result is Transfer) <==> path.is_none() || path.is_some() && (path.unwrap()@ == "/api/v1/agents/{id}/files/content"@ || path.unwrap()@ == "/api/v1/agents/{id}/files/download"@));
    proof {
        reveal_strlit("POST");
        reveal_strlit("GET");
        reveal_strlit("/api/v1/agents/{id}/files");
        reveal_strlit("/api/v1/agents/{id}/files/content");
        reveal_strlit("/api/v1/agents/{id}/files/download");
    }
    let upload = file_route(Some("/api/v1/agents/{id}/files"), "POST");
    let metadata = file_route(Some("/api/v1/agents/{id}/files"), "GET");
    assert(upload == FileRoute::Upload && metadata == FileRoute::Operation);
}

pub fn check_file_upload_length(hint: Option<u64>, limit: usize) {
    let result = file_upload_length(hint, limit);
    assert(result.is_some() <==> hint.is_some() && (hint.unwrap() as int) < limit as int); // checks file_upload_length_rule with agent_file_client::check_file_upload_length in agent_file::file_route_admission_preserves_capacity_boundaries
    assert(result.is_some() ==> result.unwrap() as int == hint.unwrap() as int);
    let edge = file_upload_length(Some(7), 8);
    let too_large = file_upload_length(Some(8), 8);
    assert(edge == Some(7usize) && too_large.is_none());
}

pub fn check_file_preview(path: &str, max_bytes: Option<u64>) {
    let result = file_preview(path, max_bytes);
    assert(result <==> path@.len() > 0 && max_bytes.is_some() && 1 <= max_bytes.unwrap() <= 1048576); // checks file_preview_rule with agent_file_client::check_file_preview in agent_file::file_route_admission_preserves_capacity_boundaries
    proof { reveal_strlit("notes"); reveal_strlit(""); }
    let allowed = file_preview("notes", Some(1048576));
    let bad = file_preview("notes", Some(1048577));
    let empty = file_preview("", Some(1));
    assert(allowed && !bad && !empty);
}

pub fn check_file_prepared_preview(path: Option<&str>, method: &str, query: Option<(&str, Option<u64>)>) {
    let result = file_prepared_preview(path, method, query);
    assert(result <==> (method@ == "GET"@ || method@ == "HEAD"@) && path.is_some() && path.unwrap()@ == "/api/v1/agents/{id}/files/content"@ && query.is_some() && query.unwrap().0@.len() > 0 && query.unwrap().1.is_some() && 1 <= query.unwrap().1.unwrap() <= 1048576); // checks file_prepared_preview_rule with agent_file_client::check_file_prepared_preview in agent_file::file_route_admission_preserves_capacity_boundaries
    proof {
        reveal_strlit("GET"); reveal_strlit("HEAD"); reveal_strlit("POST");
        reveal_strlit("/api/v1/agents/{id}/files/content"); reveal_strlit("notes");
    }
    let accepted = file_prepared_preview(Some("/api/v1/agents/{id}/files/content"), "HEAD", Some(("notes", Some(1))));
    let refused = file_prepared_preview(Some("/api/v1/agents/{id}/files/content"), "POST", Some(("notes", Some(1))));
    assert(accepted && !refused);
}

pub fn check_file_transfer(prepared: bool, length: Option<usize>) {
    let result = file_transfer(prepared, length);
    assert(!prepared ==> result == FileTransfer::Acquire(length)); // checks file_transfer_rule with agent_file_client::check_file_transfer in agent_file::file_route_admission_preserves_capacity_boundaries
    assert(prepared ==> result == FileTransfer::AlreadyPrepared);
    let held = file_transfer(true, Some(9));
    let acquire = file_transfer(false, Some(9));
    assert(held == FileTransfer::AlreadyPrepared && acquire == FileTransfer::Acquire(Some(9)));
}

pub fn check_file_permit(permit: Option<u8>) {
    let result = file_permit_result(permit);
    assert(permit.is_some() ==> result == Ok(permit)); // checks file_permit_rule with agent_file_client::check_file_permit in agent_file::file_route_admission_preserves_capacity_boundaries
    assert(permit.is_none() ==> result == Err(()));
    let held = file_permit_result(Some(9u8));
    let refused = file_permit_result(None::<u8>);
    assert(held == Ok(Some(9)) && refused == Err(()));
}

pub fn check_file_observation(observed: Result<u16,u8>, refusal: u32) {
    let result = file_observation(observed, refusal);
    assert(observed is Ok ==> result == Ok(observed->Ok_0)); // checks file_observation_rule with agent_file_client::check_file_observation in agent_file::file_input_and_refusals_preserve_original_outcomes
    assert(observed is Err ==> result == Err(refusal));
    let accepted = file_observation(Ok::<u16,u8>(42), 7u32);
    let refused = file_observation(Err::<u16,u8>(8), 7u32);
    assert(accepted == Ok(42) && refused == Err(7));
}

pub fn check_file_query(prepared: Option<u8>) {
    let result = file_query_plan(prepared);
    assert(prepared.is_some() ==> result == FileQueryPlan::Prepared(prepared.unwrap())); // checks file_query_plan_rule with agent_file_client::check_file_query in agent_file::file_input_and_refusals_preserve_original_outcomes
    assert(prepared.is_none() ==> result == FileQueryPlan::DecodeUri);
    let accepted = file_query_plan(Some(5u8));
    let fallback = file_query_plan(None::<u8>);
    assert(accepted == FileQueryPlan::Prepared(5) && fallback == FileQueryPlan::DecodeUri);
}

pub fn check_file_write(observed: Result<u8,u16>) {
    let result = file_write_input(observed);
    assert(observed is Ok ==> result == Ok(observed->Ok_0)); // checks file_write_input_rule with agent_file_client::check_file_write in agent_file::file_input_and_refusals_preserve_original_outcomes
    assert(observed is Err && observed->Err_0 == 413 ==> result == Err(FileInputError::TooLarge));
    assert(observed is Err && observed->Err_0 != 413 ==> result == Err(FileInputError::Invalid));
    let good = file_write_input(Ok(17u8));
    let large = file_write_input(Err::<u8,u16>(413));
    let invalid = file_write_input(Err::<u8,u16>(422));
    assert(good == Ok(17) && large == Err(FileInputError::TooLarge) && invalid == Err(FileInputError::Invalid));
}

pub fn check_file_resource(observed: Option<(u8,Option<u16>)>) {
    let result = file_resource(observed);
    assert(observed.is_some() ==> result == (Some(observed.unwrap().0), observed.unwrap().1)); // checks file_resource_rule with agent_file_client::check_file_resource in agent_file::file_input_and_refusals_preserve_original_outcomes
    assert(observed.is_none() ==> result == (None,None));
    let proof_context = file_resource(Some((5u8,Some(30u16))));
    let absent = file_resource(None::<(u8,Option<u16>)>);
    assert(proof_context == (Some(5),Some(30)) && absent == (None,None));
}

pub fn check_file_basename(path: &[u8]) {
    let start = file_basename_start(path);
    assert(forall|i:int| start <= i < path.len() ==> #[trigger] path@[i] != b'/'); // checks file_basename_rule with agent_file_client::check_file_basename in agent_file::file_download_encoding_preserves_exact_safe_filename
    assert(start <= path.len() && (start > 0 ==> path@[start as int - 1] == b'/'));
    let nested = file_basename_start(&[b'a', b'/', b'b', b'/', b'c']);
    let trailing = file_basename_start(&[b'a', b'/']);
    assert(nested == 4 && trailing == 2);
}

pub fn check_file_download_byte(byte: u8) {
    let result = file_download_byte(byte);
    let ghost literal = 48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95 || byte == 46;
    assert(literal ==> result == DownloadByte::Literal(byte)); // checks file_download_byte_rule with agent_file_client::check_file_download_byte in agent_file::file_download_encoding_preserves_exact_safe_filename
    assert(!literal ==> result is Escaped);
    let safe = file_download_byte(b'A');
    let quote = file_download_byte(b'"');
    let utf8 = file_download_byte(195);
    assert(safe == DownloadByte::Literal(b'A') && quote == DownloadByte::Escaped(b'2', b'2') && utf8 == DownloadByte::Escaped(b'C', b'3'));
}

pub fn check_file_failure(reason: FileFailure<u8,u16>) {
    let result = file_failure(reason);
    assert(reason is RenamePermission ==> result == FileReply::Problem(403, "file_rename_permission", "This folder does not allow renaming. Choose a writable folder or ask the owner to check its permissions.")); // checks file_failure_rule with agent_file_client::check_file_failure in agent_file::file_input_and_refusals_preserve_original_outcomes
    assert(match reason { FileFailure::Access(error) => result == FileReply::Access(error), FileFailure::Capacity(error) => result == FileReply::Capacity(error), _ => result is Problem });
    let denied = file_failure::<u8,u16>(FileFailure::RenamePermission);
    let delegated = file_failure::<u8,u16>(FileFailure::Access(11));
    assert(denied == FileReply::Problem(403, "file_rename_permission", "This folder does not allow renaming. Choose a writable folder or ask the owner to check its permissions.") && delegated == FileReply::Access(11));
}

}
