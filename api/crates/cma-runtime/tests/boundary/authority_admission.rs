use cma_runtime::authority_admission::*;
use cma_runtime::indexed_authority::{Disposition, Resource};

#[test]
fn authority_admission_boundaries() {
    assert_eq!(authority_format(65536), true);
    assert_eq!(authority_format(65537), false);
    assert_eq!(authority_stamp((1,"s",None),"s",None), true);
    assert_eq!(authority_stamp((1,"s",Some(0)),"s",None), false);
    assert_eq!(authority_epoch(1), true);
    assert_eq!(authority_epoch(0), false);
    assert_eq!(authority_kind(Disposition::Absent, Disposition::Absent), true);
    assert_eq!(authority_kind(Disposition::Absent, Disposition::Present), false);
    assert_eq!(authority_order(8, Disposition::Absent), (8u64,true));
    assert_eq!(authority_order(8, Disposition::Present), (8u64,false));
    assert_eq!(authority_retired(Disposition::Absent,Disposition::Present), true);
    assert_eq!(authority_retired(Disposition::Present,Disposition::Absent), false);
    assert_eq!(authority_stale(6,7), true);
    assert_eq!(authority_stale(7,7), false);
    assert_eq!(skill_successor(Some(2),Some(3),7,8), true);
    assert_eq!(skill_successor(Some(2),Some(3),7,7), false);
    assert_eq!(compare_latest_identity(Disposition::Present,Disposition::Present), true);
    assert_eq!(compare_latest_identity(Disposition::Absent,Disposition::Present), false);
    assert_eq!(same_coordinate((4,Disposition::Absent),(4,Disposition::Absent)), true);
    assert_eq!(same_coordinate((4,Disposition::Absent),(4,Disposition::Present)), false);
    assert_eq!(retires_before(7,7), true);
    assert_eq!(retires_before(7,8), false);
    assert_eq!(retains_incarnation(Some(2)), Some(2u64));
    assert_eq!(retains_incarnation(Some(1)), None);
    assert_eq!(removed_home(Resource::Home("a"),"a",Disposition::Absent), true);
    assert_eq!(removed_home(Resource::Home("b"),"a",Disposition::Absent), false);
    assert_eq!(advance_history(Some(1),Some(2),4,5), true);
    assert_eq!(advance_history(Some(1),Some(1),4,5), false);
}
