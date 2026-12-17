import {createHash} from 'node:crypto';
import {isDeepStrictEqual as equal} from 'node:util';
import {check} from '../cma/core.mjs';

const integer = value => Number.isSafeInteger(value) && value >= 0;
const text = value => typeof value === 'string' && value.length > 0;
const digest = value => createHash('sha256').update(value).digest('hex');
const snapshot = report => ({report_id: report.report_id, status: report.status,
  report_complete: report.report_complete, scope: report.scope, query: report.query,
  as_of: report.as_of, effective_range: report.effective_range,
  allocation_watermark: report.allocation_watermark, mapping_revision: report.mapping_revision,
  sandbox_count: report.summary?.sandbox_count});

async function refused(matrix, am, path, status, code, role = 'admin') {
  const response = await matrix.call(am, 'GET', path, undefined, [status], role);
  check(response?.code === code && !Object.hasOwn(response, 'items')
    && !Object.hasOwn(response, 'report_id'), 'report_owner_refusal_disclosed_or_untyped');
}

async function pages(matrix, am, report, kind, search = '') {
  const limit = kind === 'owners' ? 1 : 25;
  const items = [], identities = new Set(), cursors = new Set();
  let cursor, firstCursor;
  for (let index = 0; index < 50; index++) {
    const query = new URLSearchParams({limit: String(limit)});
    if (search) query.set('search', search);
    if (cursor) query.set('cursor', cursor);
    const path = `/api/v1/admin/usage/metrics/reports/${report.report_id}/${kind}?${query}`;
    const page = await matrix.call(am, 'GET', path);
    check(page?.report_id === report.report_id && Array.isArray(page.items)
      && page.items.length <= limit && (page.next === null || text(page.next)), 'report_owner_page_shape');
    if (kind === 'sandboxes') {
      check(page.as_of === report.as_of && page.total_count === report.summary.sandbox_count,
        'report_owner_cohort_metadata_changed');
    }
    for (const item of page.items) {
      const identity = kind === 'owners' ? item.subject : item.sandbox_id;
      check(text(identity) && !identities.has(identity), 'report_owner_duplicate_or_missing_identity');
      if (kind === 'owners') {
        check(item.subject.startsWith(search) && (item.display_name === undefined || text(item.display_name)),
          'report_owner_search_mismatch');
      } else check(text(item.owner?.subject), 'report_owner_cohort_owner_missing');
      identities.add(identity);
      items.push(item);
    }
    const request = matrix.current.requests.at(-1);
    check(text(request?.request_id), 'report_owner_request_identity_missing');
    Object.assign(request, {report_sha256: digest(report.report_id), report_as_of: report.as_of,
      report_page_index: index, report_page_rows: page.items.length});
    // Reauthorize the exact report and continuation as an ordinary caller too.
    await refused(matrix, am, path, 403, 'forbidden', 'user');
    if (page.next === null) return {items, firstCursor};
    check(page.items.length > 0 && !cursors.has(page.next), 'report_owner_cursor_stalled');
    cursors.add(page.next);
    firstCursor ??= page.next;
    cursor = page.next;
  }
  throw new Error('report_owner_page_budget_exhausted');
}

export async function reportOwnerPages(matrix, iteration, report) {
  await matrix.runCase('report_owner_pages', iteration, async () => {
    check(/^umr_[a-f0-9]{32}$/.test(report?.report_id) && report.status === 'ready'
      && report.report_complete === true && report.scope?.admin === true && text(report.scope.principal)
      && integer(report.as_of) && integer(report.summary?.sandbox_count) && report.summary.sandbox_count > 0,
    'report_owner_completed_fixture_required');
    const path = `/api/v1/admin/usage/metrics/reports/${report.report_id}`;
    const frozen = snapshot(report), witnesses = [];
    for (const am of ['a', 'b']) {
      check(equal(snapshot(await matrix.call(am, 'GET', path)), frozen), 'report_owner_snapshot_changed');
      const cohort = await pages(matrix, am, report, 'sandboxes');
      check(cohort.items.length === report.summary.sandbox_count, 'report_owner_cohort_incomplete');
      // Derive the oracle from every frozen Sandbox row, not the owner endpoint.
      const expected = [...new Set(cohort.items.map(item => item.owner.subject))].sort();
      const owners = await pages(matrix, am, report, 'owners');
      check(equal(owners.items.map(item => item.subject), expected), 'report_owner_frozen_cohort_mismatch');
      const prefix = expected[0].slice(0, 8);
      for (const search of [prefix, '.*']) {
        const selected = await pages(matrix, am, report, 'owners', search);
        check(equal(selected.items.map(item => item.subject), expected.filter(owner => owner.startsWith(search))),
          'report_owner_search_incomplete');
      }
      for (const query of ['limit=0', 'limit=201', 'cursor=malformed', 'search=%0A']) {
        await refused(matrix, am, `${path}/owners?${query}`, 400, 'invalid_query');
      }
      if (owners.firstCursor) {
        // A signed continuation must not be reused with a different search.
        await refused(matrix, am, `${path}/owners?search=.*&cursor=${encodeURIComponent(owners.firstCursor)}`,
          400, 'invalid_query');
      }
      if (cohort.firstCursor) {
        await refused(matrix, am, `${path}/owners?cursor=${encodeURIComponent(cohort.firstCursor)}`,
          400, 'invalid_query');
      }
      check(equal(snapshot(await matrix.call(am, 'GET', path)), frozen), 'report_owner_final_snapshot_changed');
      witnesses.push({owners: owners.items.map(item => item.subject),
        cohort: cohort.items.map(item => [item.sandbox_id, item.owner.subject]).sort()});
    }
    check(equal(witnesses[0], witnesses[1]), 'report_owner_peer_cohort_mismatch');
  });
}
