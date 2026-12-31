use cma_api_rest::agent_artifact_rules::artifact_disposition;
use vstd::prelude::*;

verus! {

pub fn check_artifact_disposition(identifier: &str) {
    let header = artifact_disposition(identifier);
    let sample = artifact_disposition("abc");
    proof {
        reveal_strlit("attachment; filename=\"artifact-");
        reveal_strlit(".bin\"");
        reveal_strlit("abc");
        reveal_strlit("attachment; filename=\"artifact-abc.bin\"");
    }
    assert(sample@ == "attachment; filename=\"artifact-abc.bin\""@); // checks artifact_disposition_rule with agent_artifact_client::check_artifact_disposition in artifact_download_metadata_preserves_filename
    assert(header@.len() == 36 + identifier@.len());
    assert(header@.subrange(31, 31 + identifier@.len() as int) == identifier@);
}

}
