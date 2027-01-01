verus! {

pub open spec fn legacy_watch_receiver_rule<T>(sender: WatchReceiverSource<T>, observer: Option<T>) -> bool {
    match sender {
        WatchReceiverSource::Legacy(value) => observer == Some(value),
        WatchReceiverSource::Admitted => observer is None,
    }
}

}
