import {ExtendedAdminMatrix} from './admin_extended.mjs';
import {ADMIN_PERMISSIONS} from './admin_matrix.mjs';

export function ownerPagesFixture(faults = {}) {
  const report = {report_id: 'umr_' + 'a'.repeat(32), status: 'ready', report_complete: true,
    scope: {admin: true, principal: 'synthetic-operator'}, query: {from: 10, to: 20},
    as_of: 20, effective_range: {from: 10, to: 20}, allocation_watermark: 'frozen',
    mapping_revision: 1, summary: {sandbox_count: 26}};
  const subjects = ['cohort-owner-a', 'cohort-owner-b', 'z-other-owner'];
  const sandboxes = Array.from({length: 26}, (_, index) => ({sandbox_id: 'sandbox-' + index,
    owner: {subject: subjects[index % subjects.length]}}));
  const rows = [], requests = [];
  let sequence = 0, submitted = 0, reportReads = 0;
  const error = new Error('api_status_503');
  if (faults.pending) report.status = 'pending';
  if (faults.incomplete) report.report_complete = false;
  const fixture = {scope: 'LOCAL_DISPOSABLE_TWO_AM', source: 'a'.repeat(40), manifest: 'sha256:' + 'b'.repeat(64),
    database_disposable: true, single_matrix_writer: true, ordinary_user_has_admin: false,
    am_origins: {a: 'http://127.0.0.1:10001', b: 'http://127.0.0.1:10002'}, admin_permissions: ADMIN_PERMISSIONS};
  const matrix = new ExtendedAdminMatrix({fixture, record: row => rows.push(row),
    request: async (role, am, method, route) => {
      requests.push({role, am, method, route});
      const response = (body, status = 200) => ({body: structuredClone(body), status,
        timing: {am, request_id: faults.missingRequest ? undefined : 'owner-page-' + ++sequence}});
      if (method === 'POST') {
        submitted++;
        if (faults.lostSubmission) throw error;
        return response(report);
      }
      if (role === 'user') return response(faults.denialLeaks ? {code: 'forbidden', items: []}
        : {code: 'forbidden'}, faults.authorizedUser ? 200 : 403);
      const url = new URL(route, 'http://localhost'), kind = url.pathname.split('/').at(-1);
      if (kind === report.report_id) {
        reportReads++;
        const value = structuredClone(report);
        if (faults.changedScope) value.scope.principal = 'another-operator';
        if (faults.finalSnapshot && reportReads > 1) value.allocation_watermark = 'changed';
        return response(value);
      }
      if (!['owners', 'sandboxes'].includes(kind)) return response({report_id: report.report_id});
      const limit = Number(url.searchParams.get('limit') ?? 50), search = url.searchParams.get('search') ?? '';
      const cursor = url.searchParams.get('cursor');
      const prefix = kind + ':' + encodeURIComponent(search) + ':';
      if (limit < 1 || limit > 200 || search.includes('\n')
        || (cursor && !cursor.startsWith(prefix))) {
        return response({code: faults.untypedInvalid ? 'wrong_code' : 'invalid_query'}, faults.acceptInvalid ? 200 : 400);
      }
      if (faults.readFails && kind === 'owners') throw error;
      let values = structuredClone(kind === 'sandboxes' ? sandboxes : subjects.map(subject => ({subject})));
      if (kind === 'sandboxes') {
        if (faults.missingSandbox) values.pop();
        if (faults.duplicateSandbox) values[1] = values[0];
        if (faults.ownerless) delete values[0].owner;
        if (faults.peerCohort && am === 'b') values[0].sandbox_id = 'different-sandbox';
      } else {
        if (faults.missingOwner) values.pop();
        if (faults.extraOwner) values.push({subject: 'zz-foreign-owner'});
        if (faults.duplicateOwner) values[1] = values[0];
        if (faults.outOfOrder) values.reverse();
        if (!faults.ignoreSearch) values = values.filter(row => row.subject.startsWith(search));
        if (faults.searchOmission && search) values.pop();
      }
      const offset = cursor ? Number(cursor.slice(prefix.length)) : 0;
      const items = values.slice(offset, offset + limit);
      let next = offset + limit < values.length ? prefix + (offset + limit) : null;
      if (faults.stalledCursor && kind === 'owners' && offset > 0) next = cursor;
      if (faults.emptyContinuation && kind === 'owners') { items.length = 0; next = prefix + '1'; }
      if (faults.unbounded && kind === 'owners') {
        items.splice(0, items.length, {subject: 'unbounded-' + offset}); next = prefix + (offset + 1);
      }
      if (faults.oversize && kind === 'owners') items.push({subject: 'extra'});
      return response({report_id: faults.wrongReport ? 'another-report' : report.report_id, items, next,
        ...(kind === 'sandboxes' ? {as_of: faults.changedAsOf ? 99 : report.as_of,
          total_count: faults.changedCount ? 99 : report.summary.sandbox_count} : {})});
    }});
  return {matrix, report, rows, requests, error, submitted: () => submitted};
}
