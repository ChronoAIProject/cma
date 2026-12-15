import { expect, type Page, type Request, type Route } from '@playwright/test';

export const accountPath = '/auth/session';
export const agentV2Path = '/api/v2/agents/:agent';
const liveStream = `${agentV2Path}/events`;
const sandboxAccess = '/api/v1/resource-access/sandbox/:sandbox';
const agentAccess = '/api/v1/resource-access/agent/:agent';
const historyExport = '/api/v1/agents/:agent/history';

const expectedFixtureErrors = new Map([
  [`${agentV2Path}/events/head`, 503],
  [`${agentV2Path}/command-reviews`, 404],
  ['/api/v1/agents/:agent/suggestions', 404],
  ['/api/v2/ui/task-experience', 404],
]);
const scenarioErrors = new Map([
  [accountPath, [503]],
  [`${agentV2Path}/queued-inputs`, [503]],
  [historyExport, [503]],
  [agentAccess, [403]],
  [sandboxAccess, [401, 403, 503]],
]);
const knownRoutes = new Set([
  ...expectedFixtureErrors.keys(),
  ...scenarioErrors.keys(),
  accountPath,
  liveStream,
  `${agentV2Path}/events/snapshot`,
  `${agentV2Path}/queued-inputs`,
  '/api/v1/account/sandbox-standing',
  '/api/v1/sandboxes',
  '/api/v1/sandboxes/:sandbox',
  '/api/v1/organizations',
  '/api/v1/agents/:agent',
  '/api/v1/agents/:agent/channel-usage',
  '/api/v1/agents/:agent/message-feedback',
  '/api/v1/agents/:agent/source',
  '/api/v1/agents/:agent/provenance',
  '/api/agent-manager/v1/agents/:agent/access-requests',
  '/api/agent-manager/v1/agents/:agent/settings',
  '/api/v1/workspaces/:workspace',
  '/auth/connections/check',
  '/agents/:agent',
  '/sandboxes/:sandbox',
]);

function routeTemplate(pathname: string) {
  // Only fixture identities and known templates can appear in evidence.
  const route = pathname
    .replace(/\/agt_contract(?=\/|$)/g, '/:agent')
    .replace(/\/sbx_route(?=\/|$)/g, '/:sandbox')
    .replace(/\/wks_route(?=\/|$)/g, '/:workspace');
  if (knownRoutes.has(route)) return route;
  if (pathname.startsWith('/api/')) return '/api/:route';
  if (pathname.startsWith('/auth/')) return '/auth/:route';
  if (pathname.startsWith('/assets/')) return '/assets/:asset';
  return '/:route';
}

type StreamCancellation = 'hidden' | 'sandbox-navigation' | 'closing';
type Phase = 'startup' | 'visible' | 'return' | 'sign-in-navigation' | StreamCancellation;
interface RequestObservation {
  route: string;
  expectedStatus?: number;
  cancelIn?: StreamCancellation | 'sign-in-navigation';
}
interface FailedRequest {
  category: 'aborted' | 'connection-reset' | 'transport-failure';
  phase: Phase;
  route: string;
}
interface EventLocation {
  phase: Phase;
  atMs: number;
  route: string;
  status: number | null;
}
interface BrowserError extends EventLocation {
  category: 'http-resource' | 'console-error' | 'type-error' | 'reference-error' | 'page-error';
}
const diagnosticLimit = 24;

export function recordReadActivity(page: Page, baseURL: string) {
  const origin = new URL(baseURL).origin;
  const starts: { at: number; endpoint: string }[] = [];
  const browserErrors: BrowserError[] = [];
  const failedResponses: (EventLocation & { expected: boolean })[] = [];
  const requests = new WeakMap<Request, RequestObservation>();
  const liveReads = new Set<RequestObservation>();
  const expectedRequestFailures: FailedRequest[] = [];
  const unexpectedRequestFailures: FailedRequest[] = [];
  const startedAt = performance.now();
  let phase: Phase = 'startup';
  let signInReadPending = false;
  let omitted = 0;
  function location(url: string) {
    if (!URL.canParse(url)) return 'unknown';
    const parsed = new URL(url);
    return parsed.origin === origin ? routeTemplate(parsed.pathname) : 'external';
  }
  const atMs = () => Math.round(performance.now() - startedAt);
  function append<T>(events: T[], event: T) {
    if (events.length === diagnosticLimit) omitted++;
    else events.push(event);
  }
  const addError = (category: BrowserError['category'], url: string, status: number | null) =>
    append(browserErrors, { category, phase, atMs: atMs(), route: location(url), status });

  page.on('request', (request) => {
    const { pathname } = new URL(request.url());
    const route = location(request.url());
    if (pathname.startsWith('/api/') || pathname.startsWith('/auth/'))
      starts.push({ at: performance.now(), endpoint: route });
    // Save the original route before LocalAgentV2 forwards the v2 request to its HTTP fixture.
    const expectedStatus =
      request.method() === 'GET' ? expectedFixtureErrors.get(route) : undefined;
    const observed: RequestObservation = { route, expectedStatus };
    requests.set(request, observed);
    if (request.method() !== 'GET') return;
    if (route === liveStream) {
      if (liveReads.size === diagnosticLimit) omitted++;
      else liveReads.add(observed);
    }
    if (route === accountPath && phase === 'sign-in-navigation' && signInReadPending) {
      observed.cancelIn = phase;
      signInReadPending = false;
    }
  });
  page.on('requestfinished', (request) => {
    const observed = requests.get(request);
    if (observed) liveReads.delete(observed);
  });
  page.on('requestfailed', (request) => {
    const observed = requests.get(request);
    const error = request.failure()?.errorText;
    const category =
      error === 'net::ERR_ABORTED' || error === 'NS_BINDING_ABORTED'
        ? 'aborted'
        : error === 'net::ERR_CONNECTION_RESET'
          ? 'connection-reset'
          : 'transport-failure';
    const expected = category === 'aborted' && observed?.cancelIn === phase;
    if (observed) liveReads.delete(observed);
    append(expected ? expectedRequestFailures : unexpectedRequestFailures, {
      category,
      phase,
      route: observed?.route ?? location(request.url()),
    });
  });
  page.on('response', (response) => {
    const status = response.status();
    if (status < 400) return;
    const request = requests.get(response.request());
    append(failedResponses, {
      phase,
      atMs: atMs(),
      route: request?.route ?? location(response.url()),
      status,
      expected: request?.expectedStatus === status,
    });
  });
  page.on('pageerror', (error) => {
    const category =
      error.name === 'TypeError'
        ? 'type-error'
        : error.name === 'ReferenceError'
          ? 'reference-error'
          : 'page-error';
    addError(category, page.url(), null);
  });
  page.on('console', (message) => {
    if (message.type() !== 'error') return;
    // Chromium's resource log has no console API arguments. Only its status is retained.
    const failure =
      message.args().length === 0
        ? /^Failed to load resource: the server responded with a status of ([45]\d{2}) \([^\r\n]*\)$/.exec(
            message.text(),
          )
        : null;
    addError(
      failure ? 'http-resource' : 'console-error',
      message.location().url,
      failure ? Number(failure[1]) : null,
    );
  });

  return {
    expectQueueCancellation(route: Route) {
      const request = route.request();
      const observed = requests.get(request);
      if (request.method() !== 'GET' || observed?.route !== `${agentV2Path}/queued-inputs`)
        throw new Error('Unregistered queue cancellation');
      observed.cancelIn = 'hidden';
    },
    expectFailure(route: Route, status: number) {
      const request = route.request();
      const observed = requests.get(request);
      if (
        request.method() !== 'GET' ||
        !observed ||
        !scenarioErrors.get(observed.route)?.includes(status)
      )
        throw new Error('Unregistered fixture failure');
      observed.expectedStatus = status;
    },
    setPhase(next: Phase) {
      phase = next;
    },
    expectCancellation(next: StreamCancellation) {
      // Only GET streams already in flight at this lifecycle boundary may abort.
      phase = next;
      for (const read of liveReads) read.cancelIn = next;
    },
    expectSignInCancellation() {
      // The synthetic redirect discards the account read triggered as the old document leaves.
      phase = 'sign-in-navigation';
      signInReadPending = true;
    },
    diagnostics() {
      const remaining = failedResponses.filter(({ expected }) => expected);
      const events = browserErrors.map((error) => {
        const index = remaining.findIndex(
          (response) =>
            error.category === 'http-resource' &&
            response.route === error.route &&
            response.status === error.status &&
            response.phase === error.phase &&
            Math.abs(response.atMs - error.atMs) <= 1_000,
        );
        const [response] = index < 0 ? [] : remaining.splice(index, 1);
        return { ...error, expected: response !== undefined, responseAtMs: response?.atMs };
      });
      return {
        browserErrors: events,
        unexpectedResponses: failedResponses.filter(({ expected }) => !expected),
        expectedRequestFailures,
        unexpectedRequestFailures,
        omitted,
      };
    },
    between(start: number, end: number) {
      const observed = starts.filter(({ at }) => at >= start && at < end);
      const totalByEndpoint: Record<string, number> = {};
      const minuteBuckets = Array.from({ length: Math.ceil((end - start) / 60_000) }, () => 0);
      for (const { endpoint, at } of observed) {
        totalByEndpoint[endpoint] = (totalByEndpoint[endpoint] ?? 0) + 1;
        minuteBuckets[Math.floor((at - start) / 60_000)]!++;
      }
      return { starts: observed.length, totalByEndpoint, minuteBuckets };
    },
    assertClean() {
      const { browserErrors, unexpectedResponses, unexpectedRequestFailures, omitted } =
        this.diagnostics();
      expect(browserErrors.filter(({ expected }) => !expected)).toEqual([]);
      expect(unexpectedResponses).toEqual([]);
      expect(unexpectedRequestFailures).toEqual([]);
      expect(omitted).toBe(0);
    },
  };
}
