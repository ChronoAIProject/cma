verus! {
use super::{retained_grants, revoke_grants_result};
broadcast use super::grant_proofs::unchanged_filter;

pub open spec fn grant_views_result(observed: Seq<(DocumentShare, Option<String>)>, views: Seq<DocumentShareView>) -> bool {
    views.len() == observed.len() && grant_view_prefix(observed, views)
}

pub open spec fn grant_view_prefix(observed: Seq<(DocumentShare, Option<String>)>, views: Seq<DocumentShareView>) -> bool {
    views.len() <= observed.len() && forall|i: int| 0 <= i < views.len() ==> {
        let input = observed[i];
        let view = #[trigger] views[i];
        view.subject == input.0.subject
            && view.permission == input.0.permission
            && view.display_name == input.1
    }
}
}
