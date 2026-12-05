import {ExtendedAdminMatrix} from './admin_extended.mjs';
import {ADMIN_PERMISSIONS} from './admin_matrix.mjs';

export function allocatedUsageFixture(faults = {}) {
  let clock = 100, sequence = 0;
  const requests = [], rows = [], error = new Error('api_status_503');
  const cohort = Array.from({length: 30}, (_, index) => ({sandbox_id: 'sandbox-' + index,
    owner: index < 28 ? 'owner-a' : 'owner-b', name: 'Synthetic Sandbox ' + index,
    status: index % 2 ? 'paused' : 'active', created_at: 10, tracking_started_at: index + 20,
    complete_lifecycle: index !== 1,
    allocation: {running: index % 2 === 0, cpu_millis: index % 2 ? 0 : 1000,
      memory_mib: index % 2 ? 0 : 1024, disk_gib: 8},
    initial: {uptime_seconds: 5, cpu_millis_seconds: 10000, memory_mib_seconds: 20480, disk_gib_seconds: 240}}));
  const units = value => ({...value, cpu_core_hours: value.cpu_millis_seconds / 3600000,
    memory_gib_hours: value.memory_mib_seconds / 3686400, disk_gib_hours: value.disk_gib_seconds / 3600});
  const project = (row, at) => {
    const {initial, ...identity} = row;
    return {...identity, as_of: at, totals: units({uptime_seconds: initial.uptime_seconds + (row.allocation.running ? at - 100 : 0),
      cpu_millis_seconds: initial.cpu_millis_seconds + row.allocation.cpu_millis * (at - 100),
      memory_mib_seconds: initial.memory_mib_seconds + row.allocation.memory_mib * (at - 100),
      disk_gib_seconds: initial.disk_gib_seconds + row.allocation.disk_gib * (at - 100)})};
  };
  const fixture = {scope: 'LOCAL_DISPOSABLE_TWO_AM', source: 'a'.repeat(40), manifest: 'sha256:' + 'b'.repeat(64),
    database_disposable: true, single_matrix_writer: true, ordinary_user_has_admin: false,
    am_origins: {a: 'http://127.0.0.1:10001', b: 'http://127.0.0.1:10002'}, admin_permissions: ADMIN_PERMISSIONS};
  const summaryCalls = new Map();
  const matrix = new ExtendedAdminMatrix({fixture, record: row => rows.push(row),
    request: async (role, am, method, route) => {
      requests.push({role, am, method, route});
      const now = faults.fixedTime ? 110 : ++clock;
      const response = (body, status = 200) => ({body: structuredClone(body), status,
        timing: {am, request_id: faults.missingRequest ? undefined : 'allocated-usage-' + ++sequence}});
      if (method !== 'GET' || route.includes('/metrics')) throw new Error('unexpected_nonlegacy_request');
      if (role === 'user') return response(faults.denialLeaks ? {code: 'forbidden', totals: {}}
        : {code: faults.untypedDenial ? 'wrong_code' : 'forbidden'}, faults.authorizedUser ? 200 : 403);
      if (!route.startsWith('/api/v1/admin/usage')) return response({items: [], next: null, runtimes: [],
        observed_at: '2026-01-01T00:00:00Z', available: true, candidates: 0, revision: 0,
        settings: {limits: {}, retention: {}}, metering_enabled: false, writes_available: true,
        operator_stop: null, last_change: null, history: []});
      const url = new URL(route, 'http://localhost'), owner = url.searchParams.get('owner');
      const selected = cohort.filter(row => owner === null || row.owner === owner);
      if (url.pathname.endsWith('/sandboxes')) {
        const limit = Number(url.searchParams.get('limit') ?? 50);
        if (limit < 1 || limit > 200) return response({code: faults.untypedInvalid ? 'wrong_code' : 'invalid_query'}, 400);
        if (faults.readFails) throw error;
        const offset = Number(url.searchParams.get('cursor') ?? 0);
        let items = selected.slice(offset, offset + limit).map(row => project(row, now));
        let next = offset + limit < selected.length ? String(offset + limit) : null;
        if (faults.missingRow && offset === 0) items.pop();
        if (faults.duplicateRow && items.length > 1) items[1] = items[0];
        if (faults.ownerLeak && owner && items.length) items[0].owner = 'foreign-owner';
        if (faults.peerIdentity && am === 'b' && items.length) items[0].sandbox_id = 'different-' + offset;
        if (faults.filteredIdentity && owner && items.length) items[0].sandbox_id = 'filtered-' + offset;
        if (faults.badRow && items.length) delete items[0].complete_lifecycle;
        if (faults.idleCompute && items.length > 1) items[1].allocation.cpu_millis = 1;
        if (faults.futureRow && items.length) items[0].as_of += 10000;
        if (faults.badRaw && items.length) items[0].totals.uptime_seconds = -1;
        if (faults.badUnits && items.length) items[0].totals.memory_gib_hours += 1;
        if (faults.unsafeRaw && items.length) items[0].totals.uptime_seconds = Number.MAX_SAFE_INTEGER + 1;
        if (faults.overflow && items.length) items[0].totals.uptime_seconds = Number.MAX_SAFE_INTEGER;
        if (faults.oversize) items = [...items, project(cohort[0], now)];
        if (faults.stalled && offset > 0) next = String(offset);
        if (faults.emptyContinuation) { items = []; next = '25'; }
        if (faults.unbounded) {
          items = [{...project(cohort[0], now), sandbox_id: 'unbounded-' + offset}]; next = String(offset + 1);
        }
        return response({items, next, as_of: faults.oldPage ? 1 : now});
      }
      const key = am + ':' + owner;
      const count = (summaryCalls.get(key) ?? 0) + 1; summaryCalls.set(key, count);
      const sums = {uptime_seconds: 0, cpu_millis_seconds: 0, memory_mib_seconds: 0, disk_gib_seconds: 0};
      for (const row of selected) for (const field of Object.keys(sums)) sums[field] += project(row, now).totals[field];
      if (faults.badTotal) sums.disk_gib_seconds += 8;
      const value = {as_of: now, measurement: 'allocated_resource_time', sandbox_count: selected.length,
        running_count: selected.filter(row => row.allocation.running).length,
        incomplete_lifecycle_count: selected.filter(row => !row.complete_lifecycle).length,
        tracking_started_at: selected.length ? Math.min(...selected.map(row => row.tracking_started_at)) : null,
        totals: units(sums)};
      if (faults.measuredSummary) value.measurement = 'measured_resource_usage';
      if (faults.changedCount && count > 1) value.sandbox_count += 1;
      if (faults.runningCount) value.running_count = 0;
      if (faults.incompleteCount) value.incomplete_lifecycle_count = 0;
      if (faults.trackingTime) value.tracking_started_at = 0;
      return response(value);
    }});
  return {matrix, rows, requests, error};
}
