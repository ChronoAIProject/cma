import {createHash, randomUUID} from 'node:crypto';
import {isDeepStrictEqual as equal} from 'node:util';
import {check} from '../cma/core.mjs';

const base = '/api/v1/admin/usage';
const integer = value => Number.isSafeInteger(value) && value >= 0;
const text = value => typeof value === 'string' && value.length > 0;
const rawFields = ['uptime_seconds', 'cpu_millis_seconds', 'memory_mib_seconds', 'disk_gib_seconds'];
const units = [['cpu_core_hours', 'cpu_millis_seconds', 3600000],
  ['memory_gib_hours', 'memory_mib_seconds', 3686400], ['disk_gib_hours', 'disk_gib_seconds', 3600]];
const hash = value => createHash('sha256').update(value).digest('hex');

function totals(value) {
  check(rawFields.every(key => integer(value?.[key])), 'allocated_usage_raw_totals_invalid');
  for (const [unit, raw, divisor] of units) {
    const expected = value[raw] / divisor;
    check(Number.isFinite(value[unit]) && value[unit] >= 0
      && Math.abs(value[unit] - expected) <= Number.EPSILON * 4 * Math.max(1, expected),
    'allocated_usage_unit_conversion_mismatch');
  }
}

function summary(value) {
  check(value?.measurement === 'allocated_resource_time' && integer(value.as_of)
    && ['sandbox_count', 'running_count', 'incomplete_lifecycle_count'].every(key => integer(value[key]))
    && value.running_count <= value.sandbox_count && value.incomplete_lifecycle_count <= value.sandbox_count
    && (value.tracking_started_at === null || integer(value.tracking_started_at)), 'allocated_usage_summary_invalid');
  totals(value.totals);
}

function rates(row) {
  return [Number(row.allocation.running), row.allocation.cpu_millis, row.allocation.memory_mib, row.allocation.disk_gib];
}

function at(rows, timestamp) {
  const value = Object.fromEntries(rawFields.map(key => [key, 0]));
  for (const row of rows) {
    check(timestamp >= row.as_of, 'allocated_usage_future_row');
    const rate = rates(row);
    for (const [index, key] of rawFields.entries()) {
      value[key] += row.totals[key] + rate[index] * (timestamp - row.as_of);
      check(integer(value[key]), 'allocated_usage_projection_overflow');
    }
  }
  return value;
}

function reconcile(rows, value) {
  check(value.sandbox_count === rows.length
    && value.running_count === rows.filter(row => row.allocation.running).length
    && value.incomplete_lifecycle_count === rows.filter(row => !row.complete_lifecycle).length
    && value.tracking_started_at === (rows.length ? Math.min(...rows.map(row => row.tracking_started_at)) : null),
  'allocated_usage_summary_counts_mismatch');
  const expected = at(rows, value.as_of);
  check(rawFields.every(key => value.totals[key] === expected[key]), 'allocated_usage_summary_totals_mismatch');
}

async function read(matrix, am, route, owner) {
  const value = await matrix.call(am, 'GET', route);
  const request = matrix.current.requests.at(-1);
  check(text(request?.request_id), 'allocated_usage_request_identity_missing');
  Object.assign(request, {usage_owner_sha256: owner === undefined ? null : hash(owner), usage_as_of: value?.as_of,
    usage_count: value?.sandbox_count ?? value?.items?.length, usage_observation_sha256: hash(JSON.stringify(value))});
  const denied = await matrix.call(am, 'GET', route, undefined, [403], 'user');
  check(denied?.code === 'forbidden' && !['items', 'totals', 'sandbox_count'].some(key => Object.hasOwn(denied, key)),
    'allocated_usage_denial_disclosed_or_untyped');
  return value;
}

async function scope(matrix, am, owner) {
  const query = new URLSearchParams(owner === undefined ? {} : {owner});
  const route = base + (query.size ? '?' + query : '');
  const before = await read(matrix, am, route, owner);
  summary(before);
  const rows = [], identities = new Set(), cursors = new Set();
  let cursor, finished = false;
  for (let pageIndex = 0; pageIndex < 50; pageIndex++) {
    const pageQuery = new URLSearchParams(query);
    pageQuery.set('limit', '25');
    if (cursor) pageQuery.set('cursor', cursor);
    const value = await read(matrix, am, `${base}/sandboxes?${pageQuery}`, owner);
    check(integer(value?.as_of) && value.as_of >= before.as_of && Array.isArray(value.items)
      && value.items.length <= 25 && (value.next === null || text(value.next)), 'allocated_usage_page_invalid');
    for (const row of value.items) {
      check(text(row.sandbox_id) && !identities.has(row.sandbox_id), 'allocated_usage_duplicate_identity');
      check(text(row.owner) && (owner === undefined || row.owner === owner), 'allocated_usage_owner_filter_mismatch');
      check(text(row.name) && text(row.status) && integer(row.created_at) && integer(row.tracking_started_at)
        && integer(row.as_of) && row.as_of >= value.as_of && row.tracking_started_at <= row.as_of
        && typeof row.complete_lifecycle === 'boolean' && typeof row.allocation?.running === 'boolean'
        && ['cpu_millis', 'memory_mib', 'disk_gib'].every(key => integer(row.allocation[key])),
      'allocated_usage_row_invalid');
      check(row.allocation.running || (row.allocation.cpu_millis === 0 && row.allocation.memory_mib === 0),
        'allocated_usage_idle_compute');
      totals(row.totals);
      identities.add(row.sandbox_id);
      rows.push(row);
    }
    if (value.next === null) { finished = true; break; }
    check(value.items.length > 0 && !cursors.has(value.next), 'allocated_usage_cursor_stalled');
    cursors.add(value.next);
    cursor = value.next;
  }
  check(finished, 'allocated_usage_page_budget_exhausted');
  const after = await read(matrix, am, route, owner);
  summary(after);
  check(after.as_of >= before.as_of && after.sandbox_count === before.sandbox_count
    && after.running_count === before.running_count && after.incomplete_lifecycle_count === before.incomplete_lifecycle_count,
  'allocated_usage_cohort_changed');
  // A read projects the live allocation tail without advancing the ledger.
  // Compare raw units at the summary's time; page timestamps need not be equal.
  reconcile(rows, after);
  return {rows, as_of: after.as_of};
}

function sameRows(left, right, code) {
  const timestamp = Math.max(left.as_of, right.as_of);
  const project = value => value.rows.map(row => ({sandbox_id: row.sandbox_id, owner: row.owner,
    status: row.status, allocation: row.allocation, complete_lifecycle: row.complete_lifecycle,
    created_at: row.created_at, tracking_started_at: row.tracking_started_at, totals: at([row], timestamp)}))
    .sort((a, b) => a.sandbox_id < b.sandbox_id ? -1 : a.sandbox_id > b.sandbox_id ? 1 : 0);
  check(equal(project(left), project(right)), code);
}

export async function allocatedUsage(matrix, iteration) {
  await matrix.runCase('allocated_usage_reconciliation', iteration, async () => {
    const witnesses = [];
    for (const am of ['a', 'b']) {
      const overall = await scope(matrix, am);
      check(overall.rows.length > 0, 'allocated_usage_disposable_cohort_missing');
      const owner = overall.rows[0].owner;
      const selected = await scope(matrix, am, owner);
      sameRows({...overall, rows: overall.rows.filter(row => row.owner === owner)}, selected,
        'allocated_usage_filtered_cohort_mismatch');
      const absent = 'absent-usage-' + randomUUID();
      check(!overall.rows.some(row => row.owner === absent), 'allocated_usage_absent_owner_collision');
      check((await scope(matrix, am, absent)).rows.length === 0, 'allocated_usage_empty_scope_not_empty');
      for (const query of ['limit=0', 'limit=201']) {
        const refused = await matrix.call(am, 'GET', `${base}/sandboxes?${query}`, undefined, [400]);
        check(refused?.code === 'invalid_query', 'allocated_usage_invalid_page_untyped');
      }
      witnesses.push(overall);
    }
    sameRows(witnesses[0], witnesses[1], 'allocated_usage_peer_cohort_mismatch');
  });
}
