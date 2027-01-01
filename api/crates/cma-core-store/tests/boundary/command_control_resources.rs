use std::{
    cell::RefCell,
    future::{ready, Future},
};

use cma_core_store::{
    agent_commands::ApplyError,
    command_control_resources::{
        read_rows,
        rules::{lookups, Lookup},
        SnapshotRows,
    },
};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::{doc, Document};

struct TestRows<F>(F);

impl<F> SnapshotRows for TestRows<F>
where
    F: FnMut() -> Option<Document>,
{
    fn next(
        &mut self,
    ) -> impl Future<Output = mongodb::error::Result<Option<Document>>> + Send + '_ {
        ready(Ok((self.0)()))
    }
}

#[tokio::test]
async fn targeted_reads_control_before_response_and_policy() {
    let lookup = lookups(Some(813_u32));
    let Lookup::Targeted { target, aliases } = lookup else {
        panic!("targeted control requires both command lookups");
    };
    assert_eq!(target, 813);
    assert_eq!(aliases, ["control", "response"]);
    let mut rows = [
        doc! {"agent": 9},
        doc! {"parent": 7},
        doc! {},
        doc! {"response": 5},
        doc! {"policy": 3},
    ]
    .into_iter();
    let observations = RefCell::new(Vec::new());
    let (row, agent, parent, policy, commands) = read_rows(
        true,
        TestRows(|| {
            observations.borrow_mut().push("next");
            rows.next()
        }),
        |row| {
            observations.borrow_mut().push("agent");
            Ok(row.get_i32("agent").unwrap())
        },
        |row| {
            observations.borrow_mut().push("parent");
            Ok(row.get_i32("parent").unwrap())
        },
    )
    .await
    .unwrap();

    assert_eq!(row, doc! {"agent": 9});
    assert_eq!((agent, parent), (9, 7));
    assert_eq!(commands.existing, None);
    assert_eq!(commands.response, Some(doc! {"response": 5}));
    assert_eq!(policy, Some(doc! {"policy": 3}));
    assert_eq!(
        observations.into_inner(),
        ["next", "agent", "next", "parent", "next", "next", "next"]
    );

    let mut truncated = [doc! {"agent": 9}, doc! {"parent": 7}, doc! {}].into_iter();
    let result = read_rows(true, TestRows(|| truncated.next()), |_| Ok(()), |_| Ok(())).await;
    assert!(matches!(
        result,
        Err(ApplyError::Domain(CommandLedgerError::Corrupt))
    ));
}

#[tokio::test]
async fn agent_decode_precedes_parent_and_empty_parent_is_missing() {
    let mut rows = [doc! {}, doc! {"parent": 7}].into_iter();
    let result = read_rows(
        true,
        TestRows(|| rows.next()),
        |row| {
            assert_eq!(row, &doc! {});
            Err::<(), _>(CommandLedgerError::Corrupt)
        },
        |_| panic!("must stop at the corrupt Agent"),
    )
    .await;
    let result: Result<(_, _, (), _, _), _> = result;
    assert!(matches!(
        result,
        Err(ApplyError::Domain(CommandLedgerError::Corrupt))
    ));
    assert_eq!(rows.next(), Some(doc! {"parent": 7}));

    let mut rows = [doc! {"agent": 9}, doc! {}, doc! {"policy": 3}].into_iter();
    let result = read_rows(
        true,
        TestRows(|| rows.next()),
        |_| Ok(()),
        |_| -> Result<(), CommandLedgerError> { panic!("empty parent is missing") },
    )
    .await;
    assert!(matches!(
        result,
        Err(ApplyError::Domain(CommandLedgerError::NotFound))
    ));
    assert_eq!(rows.next(), Some(doc! {"policy": 3}));
}

#[tokio::test]
async fn resource_only_reads_leave_command_slots_empty() {
    assert!(matches!(lookups::<u32>(None), Lookup::Resources));
    let mut rows = [
        doc! {"agent": 9},
        doc! {"parent": 7},
        doc! {"policy": 3},
        doc! {"after": 2},
    ]
    .into_iter();
    let (_, _, _, policy, commands) =
        read_rows(false, TestRows(|| rows.next()), |_| Ok(()), |_| Ok(()))
            .await
            .unwrap();
    assert_eq!(policy, Some(doc! {"policy": 3}));
    assert_eq!(commands.existing, None);
    assert_eq!(commands.response, None);
    assert_eq!(rows.next(), Some(doc! {"after": 2}));
}
