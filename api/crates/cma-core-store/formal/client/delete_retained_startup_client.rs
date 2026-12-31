use cma_core_store::delete_publication::{retained_startup::offline_startup_provenance_matches, PurgeProvenance};
use vstd::prelude::*;

verus! {
    fn offline_delete_requires_original_startup(provenance: PurgeProvenance<'_>, sandbox: &str, workspace: &str, home: &str) {
        let accepted = offline_startup_provenance_matches(provenance, sandbox, workspace, home);
        proof { reveal_strlit("boot"); }
        let original = PurgeProvenance {
            origin_fence: 1, workspace: Some("workspace"), sandbox: "sandbox",
            generation: 1, boot: "boot", home: "retained-home",
        };
        let wrong_fence = PurgeProvenance { origin_fence: 2, ..original };
        let no_workspace = PurgeProvenance { workspace: None, ..original };
        let exact = offline_startup_provenance_matches(original, "sandbox", "workspace", "retained-home");
        let wrong = offline_startup_provenance_matches(wrong_fence, "sandbox", "workspace", "retained-home");
        let missing = offline_startup_provenance_matches(no_workspace, "sandbox", "workspace", "retained-home");
        let foreign_home = offline_startup_provenance_matches(original, "sandbox", "workspace", "another-home");
        assert((accepted ==> provenance.origin_fence == 1 && provenance.sandbox@ == sandbox@ && provenance.home@ == home@) && exact && !wrong && !missing && !foreign_home); // checks offline_startup_provenance_rule with delete_retained_startup_client::offline_delete_requires_original_startup in delete_retained_startup::offline_startup_requires_the_original_binding
    }
}
