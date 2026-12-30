verus! {

pub open spec fn index_abort_predecessor_rule(
    completed: Option<bool>,
    previous: Option<PreviousAttempt<'_>>,
    image: &str,
    fence: i64,
    result: Result<(), &'static str>,
) -> bool {
    result == if completed != Some(false) {
        Err("completed manifest requires reviewed forward recovery")
    } else if previous is None {
        Err("abort requires an existing build attempt")
    } else {
        let attempt = previous->0;
        if attempt.image is Some && (attempt.image->0)@ == image@
            && attempt.fence == Some(fence)
            && attempt.outcome is Some
            && ((attempt.outcome->0)@ == "running"@ || (attempt.outcome->0)@ == "failed"@)
        {
            Ok(())
        } else {
            Err("abort attempt identity does not match")
        }
    }
}

pub open spec fn index_abort_visible_rule(
    pending: Result<usize, &'static str>, result: Result<(), &'static str>,
) -> bool {
    result == if pending is Err {
        Err(pending->Err_0)
    } else if pending == Ok(0usize) {
        Ok(())
    } else {
        Err("abort target is not visible; reconcile server build state")
    }
}

pub open spec fn index_abort_acknowledged_rule(concern_error: bool, result: Result<(), &'static str>) -> bool {
    result == if concern_error {
        Err("index drop acknowledgement uncertain; destructive barrier retained for reviewed forward recovery")
    } else {
        Ok(())
    }
}

pub open spec fn index_abort_absent_rule(pending: usize, result: Result<(), &'static str>) -> bool {
    result == if pending == 1 {
        Ok(())
    } else {
        Err("index remains after drop; destructive barrier retained for server reconciliation")
    }
}

} // verus!
