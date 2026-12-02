import assert from 'node:assert/strict';

export function commentReadFixture(faults = {}) {
  const document = {id: 'document', owner_subject: 'comment-owner', access: 'owner', revision: 7, source_revision: 2};
  const comments = [], requests = [], failures = [];
  const path = '/api/v1/documents/document';
  const transport = new Error('api_status_503');
  let postCount = 0;
  const client = role => ({request: async (am, method, route, options = {}) => {
    requests.push({role, am, method, route, ...structuredClone(options)});
    if (method === 'GET' && route === path) {
      return {body: {...document, access: role === 'owner' ? 'owner' : faults.access ?? 'read'}};
    }
    if (method === 'GET' && route === path + '/comments') {
      const items = role === 'reader' && faults.omitPeer === am ? [] : comments;
      return {body: {items: structuredClone(items), next: faults.unfinished ? 'more' : null}};
    }
    if (method === 'POST') {
      assert.equal(route, path + '/comments');
      assert.ok(options.key);
      if (role === 'reader') {
        assert.deepEqual(options.allowed, [404]);
        if (faults.mutateOnDenial) comments.push({id: 'forbidden-comment', body: options.body.body});
        return {status: faults.allowSubmission ? 201 : 404};
      }
      postCount++;
      assert.deepEqual(options.allowed, [201]);
      if (faults.beforeCommit) throw transport;
      const comment = {id: 'comment-' + postCount, body: options.body.body,
        author_subject: faults.author ?? document.owner_subject,
        document_revision: faults.revision ?? options.body.document_revision,
        created_at: '2026-01-01T00:00:00Z'};
      comments.push(comment);
      document.revision++;
      if (faults.afterCommit) throw transport;
      return {body: {comment: structuredClone(comment)}};
    }
    assert.equal(method, 'DELETE');
    assert.equal(role, 'owner');
    assert.equal(options.body.expected_revision, document.revision, 'cleanup must use the latest revision');
    if (faults.cleanup) throw new Error('cleanup_failed');
    assert.ok(route.startsWith(path + '/comments/'));
    const index = comments.findIndex(row => route.endsWith('/' + row.id));
    assert.notEqual(index, -1);
    if (!faults.keepDeleted) comments.splice(index, 1);
    document.revision++;
    return {body: structuredClone(document)};
  }});
  return {document, comments, requests, failures, transport, context: {
    owner: client('owner'), reader: client('reader'), ingress: 'a', documentId: document.id,
    recordFailure: async (stage, error) => failures.push({stage, error}),
  }};
}

// A bounded browser double executes the actual journey's response predicates,
// pagination and locator assertions. It supplies no PASS rows or coverage claims.
export function commentPage(fixture, faults = {}) {
  const origin = 'http://127.0.0.1:12345';
  const endpoint = origin + '/api/v1/documents/document/comments';
  let handler, matcher, waiter, shown = [], next = null;
  const cursors = [], reads = [];
  const action = async cursor => {
    const url = new URL(endpoint);
    if (cursor !== null) url.searchParams.set('cursor', cursor);
    assert.ok(matcher(url));
    await handler({request: () => ({url: () => url.href, method: () => 'GET'}),
      continue: async ({url: forwarded}) => {
        const actual = new URL(forwarded);
        assert.equal(actual.searchParams.get('limit'), '1');
        assert.equal(actual.searchParams.get('cursor'), cursor);
        cursors.push(cursor);
        const index = cursor === null || faults.repeatPage ? 0 : 1;
        const items = [structuredClone(fixture.comments[index])];
        if (faults.foreignComment) items[0].id = 'unrelated';
        next = cursor === null ? (faults.missingCursor ? null : 'opaque-page-2') : (faults.unfinished ? 'page-3' : null);
        shown = cursor === null ? items : [...shown, ...items];
        const response = {url: () => forwarded, request: () => ({method: () => 'GET'}),
          status: () => faults.status ?? 200, finished: async () => faults.incomplete ? 'connection_closed' : null,
          json: async () => ({items, next})};
        assert.ok(waiter.predicate(response));
        waiter.resolve(response);
      }});
  };
  const locator = (role, name, text) => ({
    getByRole: (child, options = {}) => locator(child, options.name),
    filter: ({hasText}) => locator(role, name, hasText),
    getByText: value => ({waitFor: async () => {
      if (role === 'article') {
        const row = shown.find(row => row.body === text);
        const valid = row && [row.body, faults.wrongAuthor ? 'wrong author' : row.author_subject,
          'Version ' + (faults.wrongVersion ? 0 : row.document_revision)];
        assert.ok(valid?.includes(value), 'missing attribution or comment');
        reads.push(value);
      } else assert.equal(value, 'You have view access to this document.');
    }}),
    count: async () => {
      if (role === 'article') return shown.length + (faults.extraRendered ? 1 : 0);
      if (name === 'More comments') return next || faults.keepMore ? 1 : 0;
      if (name === 'Add a comment' || name === 'Comment') return faults.editable ? 1 : 0;
      assert.fail('unexpected locator');
    },
    click: async () => {
      if (name === 'Comments') return action(null);
      assert.equal(name, 'More comments');
      return action(next);
    },
  });
  return {cursors, reads, get installed() { return Boolean(handler); }, page: {
    url: () => origin + '/artifacts/document',
    getByRole: (role, options) => locator(role, options.name),
    waitForResponse: predicate => new Promise(resolve => { waiter = {predicate, resolve}; }),
    route: async (match, run) => { matcher = match; handler = run; },
    unroute: async (match, run) => { assert.equal(match, matcher); assert.equal(run, handler); handler = undefined; },
  }};
}
