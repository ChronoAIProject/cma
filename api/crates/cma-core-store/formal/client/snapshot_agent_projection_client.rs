use cma_core_store::snapshot_agent_projection::rules::*;
use vstd::prelude::*;

verus! {
    pub fn exact_agent_projection_requires_all_mirrors() {
        let expected = ["agt", "owner", "sbx", "wks", "wkt", "create"];
        let good = projection_text_matches(expected,
            [Some("agt"), Some("owner"), Some("sbx"), Some("wks"), Some("wkt"), Some("create")]);
        let missing_creation = projection_text_matches(expected,
            [Some("agt"), Some("owner"), Some("sbx"), Some("wks"), Some("wkt"), None]);
        let foreign_owner = projection_text_matches(expected,
            [Some("agt"), Some("other"), Some("sbx"), Some("wks"), Some("wkt"), Some("create")]);
        assert(good && !missing_creation && !foreign_owner); // checks projection_text_rule as snapshot-agent-projection-text with snapshot_agent_projection_client::exact_agent_projection_requires_all_mirrors in snapshot_agent_projection::agent_projection_checks_all_literal_mirrors
    }

    pub fn projection_revision_requires_an_equal_signed_value() {
        let signed_max = projection_revision_matches(9_223_372_036_854_775_807, Some(i64::MAX));
        let negative = projection_revision_matches(u64::MAX, Some(-1));
        let missing = projection_revision_matches(0, None);
        assert(signed_max && !negative && !missing); // checks projection_revision_rule as snapshot-agent-projection-revision with snapshot_agent_projection_client::projection_revision_requires_an_equal_signed_value in snapshot_agent_projection::agent_projection_checks_all_literal_mirrors
    }
}
