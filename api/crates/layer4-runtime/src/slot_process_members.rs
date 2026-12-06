use std::collections::{BTreeMap, BTreeSet};

use super::ProcessRecord;

fn is_live_process(record: ProcessRecord) -> bool {
    !matches!(record.state, 'Z' | 'X')
}

pub(super) fn slot_live_members(
    table: &BTreeMap<i32, ProcessRecord>,
    root: i32,
    start: u64,
    cgroup_contained: bool,
    verified: &BTreeSet<(i32, u64)>,
) -> Result<(bool, Vec<(i32, ProcessRecord)>), String> {
    if table.get(&root).is_some_and(|record| {
        record.started != start || record.group != root || record.session != root
    }) {
        return Err("slot leader identity changed".into());
    }
    let mut lineage = BTreeSet::new();
    for (&pid, &record) in table {
        if record.session == root {
            if is_live_process(record) && record.started < start {
                return Err("slot session contains a contradictory process identity".into());
            }
            if pid > 1 && record.started >= start {
                lineage.insert(pid);
            }
        } else if is_live_process(record) && record.group == root {
            return Err("slot process escaped its verified session".into());
        }
    }
    if !cgroup_contained {
        for (&pid, &record) in table {
            if pid > 1
                && is_live_process(record)
                && record.started >= start
                && verified.contains(&(pid, record.started))
            {
                lineage.insert(pid);
            }
        }
        loop {
            let before = lineage.len();
            let detached_sessions = collect_detached_sessions(table, &lineage, root, start);
            for (&pid, &record) in table {
                if pid <= 1 || record.started < start {
                    continue;
                }
                let by_parent = lineage.contains(&record.parent)
                    && table
                        .get(&record.parent)
                        .is_some_and(|parent| parent.started <= record.started);
                let by_session = detached_sessions
                    .get(&record.session)
                    .is_some_and(|&min_start| record.started >= min_start);
                if by_parent || by_session {
                    lineage.insert(pid);
                }
            }
            if lineage.len() == before {
                break;
            }
        }
    }
    let members = lineage
        .into_iter()
        .filter_map(|pid| {
            let record = *table.get(&pid)?;
            is_live_process(record).then_some((pid, record))
        })
        .collect();
    Ok((table.contains_key(&root), members))
}

fn collect_detached_sessions(
    table: &BTreeMap<i32, ProcessRecord>,
    lineage: &BTreeSet<i32>,
    root: i32,
    start: u64,
) -> BTreeMap<i32, u64> {
    let mut sessions = BTreeMap::new();
    for &pid in lineage {
        let Some(&record) = table.get(&pid) else {
            continue;
        };
        let session = record.session;
        if session <= 1 || session == root {
            continue;
        }
        let min_start = match table.get(&session) {
            Some(leader)
                if leader.session == session
                    && leader.started >= start
                    && lineage.contains(&session) =>
            {
                leader.started
            }
            Some(_) => continue,
            None => start,
        };
        sessions
            .entry(session)
            .and_modify(|existing: &mut u64| *existing = (*existing).min(min_start))
            .or_insert(min_start);
    }
    sessions
}
