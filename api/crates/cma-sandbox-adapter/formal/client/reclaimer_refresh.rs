use cma_sandbox_adapter::{provider_reclaimer_refresh::*, home_export_job_shape::ExportShapeField};
use vstd::prelude::*;

verus! {

pub fn checks_refresh() {
    let shape = [ExportShapeField::Text("original")];
    let other = [ExportShapeField::Text("replacement")];
    let accept = reclaimer_refresh(
        ReclaimerIdentity { uid: "saved", generation: 3 },
        ReclaimerIdentity { uid: "saved", generation: 3 },
        &shape, &shape, true, 29u64,
    );
    let changed = reclaimer_refresh(
        ReclaimerIdentity { uid: "saved", generation: 3 },
        ReclaimerIdentity { uid: "saved", generation: 4 },
        &shape, &shape, true, 29u64,
    );
    let changed_spec = reclaimer_refresh(
        ReclaimerIdentity { uid: "saved", generation: 3 },
        ReclaimerIdentity { uid: "saved", generation: 3 },
        &shape, &shape, false, 29u64,
    );
    let changed_shape = reclaimer_refresh(
        ReclaimerIdentity { uid: "saved", generation: 3 },
        ReclaimerIdentity { uid: "saved", generation: 3 },
        &shape, &other, true, 29u64,
    );
    assert(accept == Some(29) && changed is None && changed_spec is None && changed_shape is None); // checks reclaimer_refresh_rule with reclaimer_refresh::checks_refresh in provider_reclaimer::refresh_preserves_the_complete_identity
}

}
