use cma_core_store::checkpoint_publication::rules::*;
use vstd::prelude::*;

verus! {

fn check_checkpoint_schema() {
    let known = checkpoint_schema_known(1);
    let older = checkpoint_schema_known(0);
    let newer = checkpoint_schema_known(2);
    assert(known && !older && !newer); // checks checkpoint_schema_rule with check_checkpoint_schema in checkpoint_publication::only_the_known_schema_is_read
}

fn check_checkpoint_publication_confirmed() {
    let both = checkpoint_publication_confirmed(true, Some(true));
    let sandbox = checkpoint_publication_confirmed(false, Some(true));
    let checkpoint = checkpoint_publication_confirmed(true, Some(false));
    let missing = checkpoint_publication_confirmed(true, None);
    assert(both && !sandbox && !checkpoint && !missing); // checks checkpoint_publication_confirmed_rule with check_checkpoint_publication_confirmed in checkpoint_publication::only_both_own_rows_confirm_a_publication
}

}
