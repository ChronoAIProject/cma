use cma_runtime::authority_admission::*;
use cma_runtime::indexed_authority::{Disposition, Resource};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_authority_format(length: u64) {
    let result = authority_format(length);
    let ok = authority_format(65536);
    let no = authority_format(65537);
    assert(ok && !no && (result ==> length <= 65536)); // checks authority_format_rule with authority_admission_client::check_authority_format in authority_admission::authority_admission_boundaries
}

pub fn check_authority_stamp(stored: (u32,&str,Option<u64>), sandbox: &str, generation: Option<u64>) {
    let result = authority_stamp(stored, sandbox, generation);
    let ok = authority_stamp((1,"s",None),"s",None);
    let no = authority_stamp((1,"s",Some(0)),"s",None);
    assert(ok && !no && (result ==> stored.0 == 1 && stored.2 == generation)); // checks authority_stamp_rule with authority_admission_client::check_authority_stamp in authority_admission::authority_admission_boundaries
}

pub fn check_authority_epoch(fence: u64) {
    let result = authority_epoch(fence);
    let ok = authority_epoch(1);
    let no = authority_epoch(0);
    assert(ok && !no && (result ==> fence > 0)); // checks authority_epoch_rule with authority_admission_client::check_authority_epoch in authority_admission::authority_admission_boundaries
}

pub fn check_authority_kind(stored: Disposition, actual: Disposition) {
    let result = authority_kind(stored, actual);
    let ok = authority_kind(Disposition::Absent, Disposition::Absent);
    let no = authority_kind(Disposition::Absent, Disposition::Present);
    assert(ok && !no && (result && stored is Absent ==> actual is Absent)); // checks authority_kind_rule with authority_admission_client::check_authority_kind in authority_admission::authority_admission_boundaries
}

pub fn check_authority_order(fence: u64, disposition: Disposition) {
    let result = authority_order(fence, disposition);
    let ok = authority_order(8, Disposition::Absent);
    let no = authority_order(8, Disposition::Present);
    assert(ok == (8u64,true) && no == (8u64,false) && (result.0 == fence)); // checks authority_order_rule with authority_admission_client::check_authority_order in authority_admission::authority_admission_boundaries
}

pub fn check_authority_retired(latest: Disposition, incoming: Disposition) {
    let result = authority_retired(latest, incoming);
    let ok = authority_retired(Disposition::Absent,Disposition::Present);
    let no = authority_retired(Disposition::Present,Disposition::Absent);
    assert(ok && !no && (result ==> latest is Absent)); // checks authority_retired_rule with authority_admission_client::check_authority_retired in authority_admission::authority_admission_boundaries
}

pub fn check_authority_stale(offered: u64, current: u64) {
    let result = authority_stale(offered, current);
    let ok = authority_stale(6,7);
    let no = authority_stale(7,7);
    assert(ok && !no && (result ==> current > offered)); // checks authority_stale_rule with authority_admission_client::check_authority_stale in authority_admission::authority_admission_boundaries
}

pub fn check_skill_successor(prior: Option<u64>, next: Option<u64>, previous_fence: u64, offered: u64) {
    let result = skill_successor(prior, next, previous_fence, offered);
    let ok = skill_successor(Some(2),Some(3),7,8);
    let no = skill_successor(Some(2),Some(3),7,7);
    assert(ok && !no && (result ==> offered > previous_fence && prior is Some)); // checks skill_successor_rule with authority_admission_client::check_skill_successor in authority_admission::authority_admission_boundaries
}

pub fn check_compare_latest_identity(current: Disposition, incoming: Disposition) {
    let result = compare_latest_identity(current, incoming);
    let ok = compare_latest_identity(Disposition::Present,Disposition::Present);
    let no = compare_latest_identity(Disposition::Absent,Disposition::Present);
    assert(ok && !no && (result ==> incoming is Present)); // checks compare_latest_identity_rule with authority_admission_client::check_compare_latest_identity in authority_admission::authority_admission_boundaries
}

pub fn check_same_coordinate(stored: (u64,Disposition), incoming: (u64,Disposition)) {
    let result = same_coordinate(stored, incoming);
    let ok = same_coordinate((4,Disposition::Absent),(4,Disposition::Absent));
    let no = same_coordinate((4,Disposition::Absent),(4,Disposition::Present));
    assert(ok && !no && (result ==> stored.0 == incoming.0)); // checks same_coordinate_rule with authority_admission_client::check_same_coordinate in authority_admission::authority_admission_boundaries
}

pub fn check_retires_before(first_absent: u64, present: u64) {
    let result = retires_before(first_absent, present);
    let ok = retires_before(7,7);
    let no = retires_before(7,8);
    assert(ok && !no && (result ==> present <= first_absent)); // checks retires_before_rule with authority_admission_client::check_retires_before in authority_admission::authority_admission_boundaries
}

pub fn check_retains_incarnation(incarnation: Option<u64>) {
    let result = retains_incarnation(incarnation);
    let ok = retains_incarnation(Some(2));
    let no = retains_incarnation(Some(1));
    assert(ok == Some(2u64) && no == None && (result is Some ==> result == incarnation)); // checks retains_incarnation_rule with authority_admission_client::check_retains_incarnation in authority_admission::authority_admission_boundaries
}

pub fn check_removed_home(resource: Resource<'_>, owner: &str, disposition: Disposition) {
    let result = removed_home(resource, owner, disposition);
    let ok = removed_home(Resource::Home("a"),"a",Disposition::Absent);
    let no = removed_home(Resource::Home("b"),"a",Disposition::Absent);
    assert(ok && !no && (result ==> disposition is Absent)); // checks removed_home_rule with authority_admission_client::check_removed_home in authority_admission::authority_admission_boundaries
}

pub fn check_advance_history(a: Option<u64>, b: Option<u64>, earlier: u64, later: u64) {
    let result = advance_history(a, b, earlier, later);
    let ok = advance_history(Some(1),Some(2),4,5);
    let no = advance_history(Some(1),Some(1),4,5);
    assert(ok && !no && (result ==> later > earlier)); // checks advance_history_rule with authority_admission_client::check_advance_history in authority_admission::authority_admission_boundaries
}
}
