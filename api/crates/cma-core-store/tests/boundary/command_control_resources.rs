use std::{cell::RefCell, collections::VecDeque};

use cma_core_store::command_control_resources::{read_rows, rules::lookup, ReadError};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::{doc, Document};

#[tokio::test]
async fn reads_target_rows_in_order_and_distinguishes_empty_from_exhaustion() {
    let mut cursor = [
        doc! {"agent": 9_i32},
        doc! {"parent": 7_i32},
        doc! {},
        doc! {"response": 5_i32},
        doc! {"policy": 3_i32},
    ]
    .into_iter();
    let effects = RefCell::new(Vec::new());
    let (agent_row, agent, parent, policy, commands) = read_rows(
        &mut cursor,
        lookup(Some("target")),
        |cursor| {
            let effects = &effects;
            async move {
                effects.borrow_mut().push("next");
                let row = cursor.next();
                Ok((cursor, row))
            }
        },
        |row| {
            effects.borrow_mut().push("agent");
            Ok(row.get_i32("agent").unwrap())
        },
        |row| {
            effects.borrow_mut().push("parent");
            Ok(row.get_i32("parent").unwrap())
        },
    )
    .await
    .unwrap();
    assert_eq!(agent_row, doc! {"agent":9_i32});
    assert_eq!((agent, parent), (9, 7));
    assert_eq!(commands.existing, None);
    assert_eq!(commands.response, Some(doc! {"response":5_i32}));
    assert_eq!(policy, Some(doc! {"policy":3_i32}));
    assert_eq!(
        effects.into_inner(),
        ["next", "agent", "next", "parent", "next", "next", "next"]
    );

    let mut short = [doc! {"agent":9_i32}, doc! {"parent":7_i32}, doc! {}].into_iter();
    let result = read_rows(
        &mut short,
        lookup(Some("target")),
        |cursor| async move {
            let row = cursor.next();
            Ok((cursor, row))
        },
        |_| Ok(()),
        |_| Ok(()),
    )
    .await;
    assert!(matches!(
        result,
        Err(ReadError::Ledger(CommandLedgerError::Corrupt))
    ));
}

#[tokio::test]
async fn non_targeted_read_leaves_command_rows_unread() {
    let mut cursor = VecDeque::from([
        doc! {"agent": 9_i32},
        doc! {"parent": 7_i32},
        doc! {"policy": 3_i32},
        doc! {"after": 2_i32},
    ]);
    let (_, _, _, policy, commands) = read_rows(
        &mut cursor,
        lookup::<u64>(None),
        |cursor| async move {
            let row = cursor.pop_front();
            Ok((cursor, row))
        },
        |_: &Document| Ok(()),
        |_: &Document| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(policy, Some(doc! {"policy":3_i32}));
    assert_eq!(commands.existing, None);
    assert_eq!(commands.response, None);
    assert_eq!(cursor.pop_front(), Some(doc! {"after":2_i32}));
}
