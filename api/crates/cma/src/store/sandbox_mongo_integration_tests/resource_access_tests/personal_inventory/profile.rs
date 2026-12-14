//! Local phase diagnostics on the same public router and disposable Mongo fixture.
use super::*;
use std::{collections::BTreeMap, time::Instant};
use tracing::{
    span::{Attributes, Id},
    Subscriber,
};
use tracing_subscriber::{
    layer::{Context, SubscriberExt},
    registry::LookupSpan,
    Layer,
};

type Phases = BTreeMap<String, (u128, u128)>;
#[derive(Clone, Default)]
pub(super) struct Profile(Arc<Mutex<Phases>>);
struct SpanTime {
    started: Instant,
    entered: Option<Instant>,
    busy: u128,
}
impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Profile {
    fn on_new_span(&self, _: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        ctx.span(id).unwrap().extensions_mut().insert(SpanTime {
            started: Instant::now(),
            entered: None,
            busy: 0,
        });
    }
    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        ctx.span(id)
            .unwrap()
            .extensions_mut()
            .get_mut::<SpanTime>()
            .unwrap()
            .entered = Some(Instant::now());
    }
    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        let span = ctx.span(id).unwrap();
        let mut extensions = span.extensions_mut();
        let time = extensions.get_mut::<SpanTime>().unwrap();
        if let Some(start) = time.entered.take() {
            time.busy += start.elapsed().as_micros();
        }
    }
    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let span = ctx.span(&id).unwrap();
        let extensions = span.extensions();
        let time = extensions.get::<SpanTime>().unwrap();
        let mut totals = self.0.lock().unwrap();
        let entry = totals.entry(span.name().to_owned()).or_default();
        entry.0 += time.started.elapsed().as_micros();
        entry.1 += time.busy;
    }
}
impl Profile {
    pub fn dispatch(&self) -> tracing::Dispatch {
        dispatch(Some(self.clone()))
    }
    pub fn take(&self) -> Phases {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}
pub(super) fn dispatch(phases: Option<Profile>) -> tracing::Dispatch {
    let deadlines = tracing_subscriber::fmt::layer()
        .without_time()
        .with_ansi(false)
        .with_filter(tracing_subscriber::filter::filter_fn(|m| {
            m.target() == "cma.agent_inventory.timeout"
        }));
    let phases = phases.map(|p| {
        p.with_filter(tracing_subscriber::filter::filter_fn(|m| {
            m.target() == "cma.agent_inventory"
        }))
    });
    tracing::Dispatch::new(tracing_subscriber::registry().with(deadlines).with(phases))
}
#[test]
fn phase_sampling_preserves_deadline_events() {
    for sampled in [false, true] {
        let profile = Profile::default();
        let dispatch = dispatch(sampled.then(|| profile.clone()));
        tracing::dispatcher::with_default(&dispatch, || {
            assert!(tracing::enabled!(target: "cma.agent_inventory.timeout", tracing::Level::WARN));
            let _span = tracing::debug_span!(target: "cma.agent_inventory", "serialize").entered();
        });
        assert_eq!(profile.take().contains_key("serialize"), sampled);
    }
}
pub(super) fn report(requests: &[Phases]) {
    let mut grouped: BTreeMap<String, Vec<(u128, u128)>> = BTreeMap::new();
    for request in requests {
        for (name, times) in request {
            grouped.entry(name.clone()).or_default().push(*times);
        }
    }
    for (phase, mut times) in grouped {
        times.sort_unstable();
        let n = times.len();
        let mean = times.iter().map(|t| t.0).sum::<u128>() / n as u128;
        let busy = times.iter().map(|t| t.1).sum::<u128>() / n as u128;
        println!("AGENT_LIST_PHASE phase={phase} requests={n} mean_wall_us={mean} mean_active_us={busy} p95_wall_us={}",times[(n*95).div_ceil(100)-1].0);
    }
}
pub(super) async fn server(f: &fixture::Fixture, enable: bool) {
    if enable {
        f.client
            .database(&f.name)
            .create_collection("system.profile")
            .capped(true)
            .size(128 * 1024 * 1024)
            .await
            .unwrap();
    }
    f.client
        .database(&f.name)
        .run_command(doc! {"profile":if enable {2} else {0},"slowms":0})
        .await
        .unwrap();
}
// Count actual server commands as an independent check on connection checkouts.
// Profiling must not install the driver's eager full-reply BSON observer.
pub(super) async fn server_report(f: &fixture::Fixture) -> meter::Stats {
    let mut cursor = f
        .client
        .database(&f.name)
        .collection::<Document>("system.profile")
        .find(doc! {"appName":&f.app_name})
        .await
        .unwrap();
    let mut groups: BTreeMap<String, Vec<(i64, i64, i64)>> = BTreeMap::new();
    let mut counts = meter::Stats::default();
    while cursor.advance().await.unwrap() {
        let row: Document = cursor.deserialize_current().unwrap();
        let command = row.get_document("command").expect("profiled command");
        let key = command_key(&row).unwrap();
        if row.contains_key("errCode") || row.contains_key("exception") {
            counts.failed += 1;
            let code = row
                .get_i64("errCode")
                .or_else(|_| row.get_i32("errCode").map(i64::from))
                .ok();
            eprintln!(
                "LIST_SERVER_FAILURE app={} command={key} code={code:?}",
                f.app_name
            );
        }
        *counts.commands.entry(key).or_default() += 1;
        let op = row.get_str("op").unwrap_or("none");
        let name = command
            .get_str("comment")
            .unwrap_or_else(|_| row.get_str("ns").unwrap_or(op));
        let integer = |field| {
            row.get_i64(field)
                .or_else(|_| row.get_i32(field).map(i64::from))
                .unwrap_or(0)
        };
        groups.entry(format!("{op}/{name}")).or_default().push((
            integer("millis"),
            integer("cpuNanos"),
            integer("docsExamined"),
        ));
    }
    for (phase, mut rows) in groups {
        rows.sort_unstable();
        let n = rows.len();
        println!("AGENT_LIST_SERVER phase={phase} commands={n} sum_ms={} p95_ms={} sum_cpu_ns={} docs_examined={}",
            rows.iter().map(|r|r.0).sum::<i64>(),rows[(n*95).div_ceil(100)-1].0,
            rows.iter().map(|r|r.1).sum::<i64>(),rows.iter().map(|r|r.2).sum::<i64>());
    }
    counts
}

fn command_key(row: &Document) -> Result<String, &'static str> {
    let command = row.get_document("command").map_err(|_| "missing command")?;
    // Mongo truncates large pipeline text in system.profile. Never use or log
    // that text as a metric label; these fixed comments identify our aggregates.
    if command.contains_key("$truncated") {
        if !matches!(row.get_str("op"), Ok("command"))
            || !row.get_str("ns").is_ok_and(|ns| ns.ends_with(".agents"))
            || !matches!(
                command.get_str("comment"),
                Ok("cma.personal_agent_inventory"
                    | "cma.personal_agent_evidence"
                    | "cma.personal_agent_selection")
            )
        {
            return Err("unrecognized truncated command metadata");
        }
        return Ok("agents/aggregate".into());
    }
    let (operation, value) = command.iter().next().ok_or("empty command")?;
    let collection = if operation == "getMore" {
        command
            .get_str("collection")
            .map_err(|_| "missing collection")?
    } else {
        value.as_str().ok_or("missing collection")?
    };
    Ok(format!("{collection}/{operation}"))
}

#[test]
fn profiler_counts_normal_and_truncated_commands_without_query_labels() {
    for (command, expected) in [
        (doc! {"find":"auth_subjects"}, "auth_subjects/find"),
        (
            doc! {"getMore":42_i64,"collection":"agents"},
            "agents/getMore",
        ),
        (doc! {"aggregate":"agents"}, "agents/aggregate"),
        (
            doc! {"$truncated":"private query text","comment":"cma.personal_agent_evidence"},
            "agents/aggregate",
        ),
    ] {
        let row = doc! {"command":command,"op":"command","ns":"test.agents"};
        assert_eq!(command_key(&row), Ok(expected.into()));
    }
    for row in [
        doc! {},
        doc! {"command":{}},
        doc! {"command":{"getMore":42_i64}},
        doc! {"command":{"$truncated":"private query text"},"op":"command","ns":"test.agents"},
        doc! {"command":{"$truncated":"private query text","comment":"cma.personal_agent_evidence"},"op":"query","ns":"test.agents"},
        doc! {"command":{"$truncated":"private query text","comment":"cma.personal_agent_evidence"},"op":"command","ns":"test.other"},
    ] {
        assert!(command_key(&row).is_err());
    }
}
