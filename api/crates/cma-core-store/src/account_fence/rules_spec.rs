verus! {
    pub open spec fn subject_admission_fence_result(subject: &str, result: SubjectFence) -> bool {
        &&& result.subject@ == subject@
        &&& result.collection@ == "sandbox_admissions"@
        &&& result.subject_key@ == "_id"@
        &&& result.upsert
        &&& result.increment_operator@ == "$inc"@
        &&& result.fence_key@ == "fence"@
        &&& result.increment == 1
        &&& result.insert_operator@ == "$setOnInsert"@
        &&& result.schema_key@ == "document_schema_version"@
        &&& result.schema == DOCUMENT_SCHEMA_VERSION
    }
}
