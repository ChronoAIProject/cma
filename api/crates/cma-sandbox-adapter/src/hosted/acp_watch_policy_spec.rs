verus! {

pub open spec fn legacy_watch_receiver_rule<T>(sender: Option<T>, observer: Option<T>) -> bool {
    observer == sender
}

}
