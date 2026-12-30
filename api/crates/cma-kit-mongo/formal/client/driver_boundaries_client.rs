use cma_kit_mongo::{
    finish_record_serialization, majority_collection_options, majority_collection_options_rule,
    record_serialization_result, snapshot_collection_action, snapshot_collection_action_rule,
    topology::{check_hello_reply, hello_command, hello_reply_result, topology_hello_command_rule},
    MajorityCollectionOptions, SnapshotCollectionAction,
};

verus! {

pub fn check_record_serialization(serialized: Result<u32, String>) {
    let ghost original = serialized;
    let render = |error: String| -> (message: String) ensures message == error { error };
    let result = finish_record_serialization(serialized, render);
    assert forall |error: String, message: String| #[trigger] render.ensures((error,), message)
        implies message == error by {};
    assert(result == original); // checks record_serialization_result as record-serialization with check_record_serialization in serialization_preserves_shape_and_driver_error

    assert(record_serialization_result(Ok(17u32), render, Ok(17u32)));
    assert(!record_serialization_result(Ok(17u32), render, Ok(19u32)));
    let empty = String::new();
    assert(render.ensures((empty,), empty));
    assert(record_serialization_result(Err::<u32, _>(empty), render, Err(empty)));
    assert(!record_serialization_result(Err::<u32, _>(empty), render, Ok(17u32)));
}

pub fn check_majority_collection_options(name: &str) {
    let options = majority_collection_options(name);
    assert(options.majority_read && options.majority_write && options.name@ == name@); // checks majority_collection_options_rule as majority-collection-options with check_majority_collection_options in majority_collection_overrides_read_and_write_concerns

    proof {
        reveal_strlit(" Authority ");
        reveal_strlit("Authority");
        reveal_strlit(" authority ");
    }
    let ghost both = MajorityCollectionOptions {
        name: " Authority ", majority_read: true, majority_write: true,
    };
    let ghost only_read = MajorityCollectionOptions {
        name: " Authority ", majority_read: true, majority_write: false,
    };
    let ghost only_write = MajorityCollectionOptions {
        name: " Authority ", majority_read: false, majority_write: true,
    };
    assert(majority_collection_options_rule(" Authority ", both));
    assert(!majority_collection_options_rule("Authority", both));
    assert(!majority_collection_options_rule(" authority ", both));
    assert(!majority_collection_options_rule(" Authority ", only_read));
    assert(!majority_collection_options_rule(" Authority ", only_write));
}

pub fn check_snapshot_collection_action(snapshot: bool) {
    let action = snapshot_collection_action(snapshot);
    let expected = if snapshot {
        SnapshotCollectionAction::UseSnapshotReadConcern
    } else {
        SnapshotCollectionAction::CloneSource
    };
    assert(action == expected); // checks snapshot_collection_action_rule as snapshot-collection-action with check_snapshot_collection_action in collection_concerns_preserve_existing_options

    assert(snapshot_collection_action_rule(true, SnapshotCollectionAction::UseSnapshotReadConcern));
    assert(snapshot_collection_action_rule(false, SnapshotCollectionAction::CloneSource));
    assert(!snapshot_collection_action_rule(false, SnapshotCollectionAction::UseSnapshotReadConcern));
    assert(!snapshot_collection_action_rule(true, SnapshotCollectionAction::CloneSource));
}

pub fn check_topology_hello_command() {
    let (name, argument) = hello_command();
    assert(name@ == "hello"@ && argument == 1); // checks topology_hello_command_rule as topology-hello-command with check_topology_hello_command in topology_query::topology_query_preserves_command_and_result

    proof {
        reveal_strlit("hello");
        reveal_strlit("Hello");
        reveal_strlit("hello ");
        reveal_strlit("isMaster");
    }
    assert(topology_hello_command_rule(("hello", 1)));
    assert(!topology_hello_command_rule(("hello", 0)));
    assert(!topology_hello_command_rule(("Hello", 1)));
    assert(!topology_hello_command_rule(("hello ", 1)));
    assert(!topology_hello_command_rule(("isMaster", 1)));
}

pub fn check_topology_reply(reply: Result<i32, i32>) {
    let check = |version: i32| -> (verdict: Result<(), i32>)
        ensures verdict == if version < 13 { Err(version) } else { Ok(()) }
    {
        if version < 13 { Err(version) } else { Ok(()) }
    };
    let result = check_hello_reply(reply, check);
    let ghost expected = match reply {
        Err(code) => Err(code),
        Ok(version) => if version >= 13 { Ok(Ok(())) } else { Ok(Err(version)) },
    };
    assert forall |version: i32, verdict: Result<(), i32>|
        #[trigger] check.ensures((version,), verdict)
        implies verdict == if version < 13 { Err(version) } else { Ok(()) } by {};
    assert(result == expected); // checks hello_reply_result as topology-hello-reply with check_topology_reply in topology_query::topology_query_preserves_command_and_result

    assert(check.ensures((12i32,), Err(12i32)));
    assert(check.ensures((13i32,), Ok(())));
    assert(hello_reply_result(Ok(12i32), check, Ok::<_, i32>(Err(12i32))));
    assert(!hello_reply_result(Ok(12i32), check, Ok::<_, i32>(Ok(()))));
    assert(hello_reply_result(Ok(13i32), check, Ok::<_, i32>(Ok(()))));
    assert(!hello_reply_result(Ok(13i32), check, Ok::<_, i32>(Err(13i32))));
    assert(!hello_reply_result(Ok(13i32), check, Err(13i32)));
    assert(hello_reply_result(Err::<i32, _>(8241i32), check, Err(8241i32)));
    assert(!hello_reply_result(Err::<i32, _>(8241i32), check, Ok(Err(8241i32))));
}

}
