use cma_core_store::account_fence::rules::subject_fence;
use vstd::prelude::*;

verus! {
    fn fence_is_scoped_to_the_subject_and_only_initializes_schema_on_insert(subject: &str) {
        let arbitrary = subject_fence(subject);
        let first = subject_fence("first");
        let second = subject_fence("second");
        proof {
            reveal_strlit("$setOnInsert"); reveal_strlit("$set");
            let exact_scope = arbitrary.subject@ == subject@ && arbitrary.collection@ == "sandbox_admissions"@
                && arbitrary.subject_key@ == "_id"@ && first.subject@ == "first"@ && second.subject@ == "second"@;
            let exact_write = arbitrary.upsert && arbitrary.increment_operator@ == "$inc"@
                && arbitrary.fence_key@ == "fence"@ && arbitrary.increment == 1
                && arbitrary.insert_operator@ == "$setOnInsert"@
                && arbitrary.schema_key@ == "document_schema_version"@ && arbitrary.schema == 1;
            assert(exact_scope && exact_write); // checks subject_admission_fence_result with account_fence_client::fence_is_scoped_to_the_subject_and_only_initializes_schema_on_insert in account_fence::subject_fence_uses_one_upsert_and_preserves_the_stored_schema
        }
    }
}
