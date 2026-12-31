verus! {

pub open spec fn file_route_rule(path: Option<&str>, method: &str, result: FileRoute) -> bool {
    let upload = path.is_some() && path.unwrap()@ == "/api/v1/agents/{id}/files"@ && method@ == "POST"@;
    let transfer = path.is_none() || path.is_some()
        && (path.unwrap()@ == "/api/v1/agents/{id}/files/content"@
            || path.unwrap()@ == "/api/v1/agents/{id}/files/download"@);
    &&& (result is Upload <==> upload)
    &&& (result is Transfer <==> transfer)
    &&& (result is Operation <==> !upload && !transfer)
}

pub open spec fn file_upload_length_rule(hint: Option<u64>, limit: usize, result: Option<usize>) -> bool {
    &&& (result.is_some() <==> hint.is_some() && (hint.unwrap() as int) < limit as int)
    &&& (result.is_some() ==> result.unwrap() as int == hint.unwrap() as int)
}

pub open spec fn file_preview_rule(path: &str, max_bytes: Option<u64>, result: bool) -> bool {
    result <==> path@.len() > 0 && max_bytes.is_some() && 1 <= max_bytes.unwrap() <= 1048576
}

pub open spec fn file_prepared_preview_rule(
    path: Option<&str>, method: &str, query: Option<(&str, Option<u64>)>, result: bool,
) -> bool {
    result <==> (method@ == "GET"@ || method@ == "HEAD"@)
        && path.is_some() && path.unwrap()@ == "/api/v1/agents/{id}/files/content"@
        && query.is_some() && query.unwrap().0@.len() > 0
        && query.unwrap().1.is_some() && 1 <= query.unwrap().1.unwrap() <= 1048576
}

pub open spec fn file_transfer_rule(prepared: bool, length: Option<usize>, result: FileTransfer) -> bool {
    &&& (result is AlreadyPrepared <==> prepared)
    &&& (!prepared ==> result == FileTransfer::Acquire(length))
}

pub open spec fn file_permit_rule<P>(permit: Option<P>, result: Result<Option<P>, ()>) -> bool {
    &&& (result is Ok <==> permit.is_some())
    &&& (permit.is_some() ==> result == Ok(permit))
    &&& (permit.is_none() ==> result == Err(()))
}

pub open spec fn file_observation_rule<T,E,R>(observed: Result<T,E>, refusal: R, result: Result<T,R>) -> bool {
    &&& (result is Ok <==> observed is Ok)
    &&& (observed is Ok ==> result->Ok_0 == observed->Ok_0)
    &&& (observed is Err ==> result == Err(refusal))
}

pub open spec fn file_query_plan_rule<T>(prepared: Option<T>, result: FileQueryPlan<T>) -> bool {
    &&& (result is DecodeUri <==> prepared.is_none())
    &&& (prepared.is_some() ==> result == FileQueryPlan::Prepared(prepared.unwrap()))
}

pub open spec fn file_write_input_rule<T>(observed: Result<T,u16>, result: Result<T,FileInputError>) -> bool {
    &&& (result is Ok <==> observed is Ok)
    &&& (observed is Ok ==> result->Ok_0 == observed->Ok_0)
    &&& (result == Err(FileInputError::TooLarge) <==> observed is Err && observed->Err_0 == 413)
    &&& (result == Err(FileInputError::Invalid) <==> observed is Err && observed->Err_0 != 413)
}

pub open spec fn file_resource_rule<C,K>(observed: Option<(C,Option<K>)>, result: (Option<C>,Option<K>)) -> bool {
    &&& (observed.is_none() ==> result == (None,None))
    &&& (observed.is_some() ==> result == (Some(observed.unwrap().0), observed.unwrap().1))
}

pub open spec fn file_basename_rule(path: Seq<u8>, start: usize) -> bool {
    &&& start <= path.len()
    &&& (start > 0 ==> path[start as int - 1] == b'/')
    &&& forall|i:int| start <= i < path.len() ==> #[trigger] path[i] != b'/'
}

pub open spec fn safe_download_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
        || byte == 45 || byte == 95 || byte == 46
}

pub open spec fn uppercase_hex_digit(n: int) -> int {
    if n < 10 { 48 + n } else { 55 + n }
}

pub open spec fn file_download_byte_rule(byte: u8, result: DownloadByte) -> bool {
    &&& (result is Literal <==> safe_download_byte(byte))
    &&& (safe_download_byte(byte) ==> result == DownloadByte::Literal(byte))
    &&& (!safe_download_byte(byte) ==> result == DownloadByte::Escaped(
        uppercase_hex_digit(byte as int / 16) as u8,
        uppercase_hex_digit(byte as int % 16) as u8))
}

pub open spec fn file_failure_rule<A,C>(reason: FileFailure<A,C>, result: FileReply<A,C>) -> bool {
    &&& (result is Access <==> reason is Access)
    &&& (match reason { FileFailure::Access(error) => result == FileReply::Access(error), _ => true })
    &&& (result is Capacity <==> reason is Capacity)
    &&& (match reason { FileFailure::Capacity(error) => result == FileReply::Capacity(error), _ => true })
    &&& (reason is NotFound ==> result == FileReply::Problem(404, "file_not_found", "File or directory does not exist."))
    &&& (reason is TooLarge ==> result == FileReply::Problem(413, "file_too_large", "File exceeds the selected size limit."))
    &&& (reason is Invalid ==> result == FileReply::Problem(400, "invalid_file_request", "File path or content is invalid."))
    &&& (reason is NameTooLong ==> result == FileReply::Problem(400, "file_name_too_long", "File and folder names must be at most 255 UTF-8 bytes."))
    &&& (reason is NotReady ==> result == FileReply::Problem(409, "file_runtime_not_ready", "The Agent runtime is not ready."))
    &&& (reason is Conflict ==> result == FileReply::Problem(409, "file_conflict", "The file changed; refresh before saving."))
    &&& (reason is RenameDisabled ==> result == FileReply::Problem(409, "file_rename_disabled", "File rename is not enabled."))
    &&& (reason is NameTaken ==> result == FileReply::Problem(409, "file_name_taken", "A file or folder already has that name. Choose a different name."))
    &&& (reason is RenamePermission ==> result == FileReply::Problem(403, "file_rename_permission", "This folder does not allow renaming. Choose a writable folder or ask the owner to check its permissions."))
    &&& (reason is Unsupported ==> result == FileReply::Problem(409, "file_runtime_unsupported", "This runtime does not expose its persistent home."))
    &&& (reason is Unavailable ==> result == FileReply::Problem(503, "file_unavailable", "Filesystem access is temporarily unavailable."))
}

}
