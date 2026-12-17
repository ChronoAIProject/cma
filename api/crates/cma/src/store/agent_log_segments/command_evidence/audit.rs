use super::*;

/// Plan point reads against one Agent's immutable snapshot. The selected tail
/// rows are shared only inside this call, after the original range proof.
pub(in crate::store) async fn read_for_audit<'a>(
    store: &MongoSandboxStore,
    source: &EvidenceSource,
    mut commands: impl ExactSizeIterator<Item = &'a AdmittedAgentCommand>,
    session: &mut ClientSession,
) -> Result<Vec<Result<CommandEvidence>>> {
    if commands.len() == 1 {
        let command = commands.next().expect("one audit command");
        return Ok(vec![read_certified(store, source, command, session)
            .await
            .map_err(audit_error)]);
    }
    let mut plans = Vec::with_capacity(commands.len());
    for command in commands {
        let prepared = match plan(store, source, command, session).await {
            Err(ReadError::Read(error @ TransactionLogError::Driver(_))) => return Err(error),
            prepared => prepared,
        };
        plans.push((command, prepared));
    }

    let mut tail = points::AuditTail::new(
        plans
            .iter()
            .filter_map(|(_, prepared)| prepared.as_ref().ok())
            .flat_map(EvidencePlan::requested)
            .flatten()
            .filter(|seq| *seq >= source.head.active_start_seq as u64),
    );
    let mut results = Vec::with_capacity(plans.len());
    for (command, prepared) in plans {
        let result = match prepared {
            Ok(prepared) => match points::read_with_tail(
                store,
                &source.head,
                prepared.requested(),
                &mut tail,
                session,
            )
            .await
            {
                Ok(rows) => prepared
                    .certify(source, command, &rows)
                    .map_err(audit_error),
                Err(error @ TransactionLogError::Driver(_)) => return Err(error),
                Err(error) => Err(error),
            },
            Err(error) => Err(audit_error(error)),
        };
        results.push(result);
    }
    Ok(results)
}

fn audit_error(error: ReadError) -> TransactionLogError {
    match error {
        ReadError::Read(error) => error,
        ReadError::Missing | ReadError::Contradiction => corrupt().into(),
    }
}
