use cma_sandbox_adapter::provider_reclaimer_capture_scope::{
    reclaimer_capture_scope, ReclaimerLabels,
};
use vstd::prelude::*;

verus! {

pub fn checks_capture_scope() {
    let target = ("runtime", "namespace");
    let correct = Some("runtime");
    let scope = Some("namespace");
    let foreign_namespace = reclaimer_capture_scope(target, None, correct, Some("other"), None);
    let missing = reclaimer_capture_scope(target, Some("creator"), correct, scope, None);
    let different_id = reclaimer_capture_scope(target, Some("creator"), correct, scope, Some(
        ReclaimerLabels { sandbox: Some("other"), creator: None },
    ));
    let different_creator = reclaimer_capture_scope(target, Some("creator"), correct, scope, Some(
        ReclaimerLabels { sandbox: correct, creator: None },
    ));
    let unscoped_creator = reclaimer_capture_scope(target, None, correct, scope, Some(
        ReclaimerLabels { sandbox: correct, creator: None },
    ));
    assert(foreign_namespace is ScopeChanged && missing is MissingLabels // checks reclaimer_capture_scope_rule with reclaimer_capture_scope::checks_capture_scope in provider_reclaimer::capture_scope_checks_name_namespace_and_labels_in_order
        && different_id is ProviderIdChanged && different_creator is CreatorChanged
        && unscoped_creator is Qualified);
}

}
