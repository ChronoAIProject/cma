verus! {
    #[verifier::prophetic]
    pub open spec fn record_error_renderer_ready<T, E, R: FnOnce(E) -> String>(
        serialized: Result<T, E>,
        render: R,
    ) -> bool {
        match serialized {
            Ok(_) => true,
            Err(error) => render.requires((error,)),
        }
    }

    #[verifier::prophetic]
    pub open spec fn record_serialization_result<T, E, R: FnOnce(E) -> String>(
        serialized: Result<T, E>,
        render: R,
        result: Result<T, String>,
    ) -> bool {
        match serialized {
            Ok(value) => result == Ok(value),
            Err(error) => match result {
                Ok(_) => false,
                Err(message) => render.ensures((error,), message),
            },
        }
    }
}

verus! {

pub open spec fn record_version_rule<T>(
    observed: StoredRecordVersion<T>,
    expected: i64,
    result: Result<(), StoredRecordVersion<T>>,
) -> bool {
    &&& (result is Ok) <==> match observed {
        StoredRecordVersion::Int32(version) => version as int == expected as int,
        StoredRecordVersion::Int64(version) => version == expected,
        _ => false,
    }
    &&& (result is Err) ==> result->Err_0 == observed
}

pub open spec fn stored_record_rule<T, E>(
    version: Result<(), E>,
    record: Option<T>,
    result: Result<T, RecordRefusal<E>>,
) -> bool {
    match result {
        Ok(decoded) => version is Ok && record == Some(decoded),
        Err(RecordRefusal::Version(error)) => version == Err::<(), E>(error),
        Err(RecordRefusal::MissingRecord) => version is Ok && record is None,
    }
}

} // verus!
