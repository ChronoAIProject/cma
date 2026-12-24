import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useLayoutEffect, useState } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { DocumentNavigationGuard } from '../documents/DocumentNavigationGuard';
import { useSandboxPageNavigation } from '../sandbox/useSandboxPageNavigation';
import { claimDocumentShareToken } from '../state/documentShare';
import {
  resetVerifiedHandoffOwner,
  retainVerifiedHandoffOwner,
} from '../state/verifiedHandoff';
import { openAddress } from './navigation';
import { router as library } from './router';
import { RouterRoot } from './RouterRoot';
import { routePath, type AppRoute, type AppRouter } from './routes';
import { useAppRouter, useVisitState } from './useRouter';

/*
 * What a switch to the library's own history, blocker and page hooks would lose:
 * work in the hidden portal, the values of a hidden page, entries from today's release,
 * the secrecy of share tokens, and every change after one that the browser refused.
 */

const id = `doc_${'a'.repeat(32)}`;
const token = 'b'.repeat(64);
const document: AppRoute = { kind: 'document', documentId: id };
const gateway: AppRoute = { kind: 'event_gateway' };
const owner = { owner: 'viewer-a' };
const address = () => window.location.pathname + window.location.search + window.location.hash;

let router: AppRouter;

function Document({ dirty }: { readonly dirty: boolean }) {
  return (
    <>
      <input aria-label="Draft" defaultValue="Unsaved" />
      <DocumentNavigationGuard id={id} protectedChanges={dirty} saving={false} />
    </>
  );
}

function Sandbox() {
  const { tab, selectTab } = useSandboxPageNavigation('loading');
  return <button onClick={() => selectTab('machine')}>{tab}</button>;
}

function Library() {
  const [saved] = useVisitState('artifacts', owner);
  return <output aria-label="Filter">{saved?.query}</output>;
}

/** Agent Manager keeps its page mounted while Event Gateway shows, as `App` does. */
function Portals({ dirty = true }: { readonly dirty?: boolean }) {
  const current = useAppRouter();
  useLayoutEffect(() => {
    router = current;
  });
  const shown = current.backgroundRoute ?? current.route;
  const [page, setPage] = useState(shown);
  if (shown.kind !== 'event_gateway' && shown !== page) setPage(shown);
  return (
    <>
      <output aria-label="Page">{current.route.kind}</output>
      <div hidden={shown.kind === 'event_gateway'}>
        {page.kind === 'document' && <Document dirty={dirty} />}
        {page.kind === 'sandbox' && <Sandbox key={page.sandboxId} />}
        {page.kind === 'artifacts' && <Library />}
      </div>
    </>
  );
}

function open(at: string, state: unknown = null, dirty = true) {
  window.history.pushState(state, '', at);
  return render(
    <RouterRoot>
      <Portals dirty={dirty} />
    </RouterRoot>,
  );
}

const page = () => screen.getByLabelText('Page').textContent;
const button = (name: string) => screen.getByRole('button', { name });
const navigate = (route: AppRoute) => act(async () => router.navigate(route));
const warnsOnReload = () => !fireEvent(window, new Event('beforeunload', { cancelable: true }));
const traverse = (delta: number) =>
  act(async () => {
    const moved = new Promise((resolve) =>
      window.addEventListener('popstate', resolve, { once: true }),
    );
    window.history.go(delta);
    await moved;
  });

beforeEach(() => {
  sessionStorage.clear();
  resetVerifiedHandoffOwner();
  window.history.pushState(null, '', '/');
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('protects a document in the hidden portal, and asks only where it would be discarded', async () => {
  open(`/artifacts/${id}`);
  const draft = screen.getByLabelText('Draft');
  await navigate(gateway);
  expect(screen.queryByRole('dialog')).toBeNull();
  expect([page(), address()]).toEqual(['event_gateway', '/event-gateway']);
  expect(warnsOnReload()).toBe(true);

  await navigate({ kind: 'inventory' });
  expect(screen.getByRole('dialog', { name: 'Leave without saving?' })).toBeVisible();
  fireEvent.click(button('Stay'));
  await navigate(gateway);
  expect(address()).toBe('/event-gateway');
  await navigate(document);
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.getByLabelText('Draft')).toBe(draft);

  await navigate({ kind: 'usage' });
  expect(screen.queryByRole('dialog')).toBeNull();
  await navigate({ kind: 'inventory' });
  fireEvent.click(button('Leave without saving'));
  await waitFor(() => expect(page()).toBe('inventory'));
  expect(screen.queryByLabelText('Draft')).toBeNull();
  expect(warnsOnReload()).toBe(false);
});

it('leaves a hidden page its parameters and values, and returns to them', async () => {
  open('/sandboxes/sbx_1');
  const tab = button('overview');
  fireEvent.click(tab);
  expect(address()).toBe('/sandboxes/sbx_1?tab=machine');
  const left = router.route;
  await navigate(gateway);
  // Hidden, but mounted, so a change of its own must not reach the address of the other portal.
  expect(tab).toHaveTextContent('machine');
  fireEvent.click(tab);
  expect(address()).toBe('/event-gateway');
  await act(async () => router.navigate(left, { restore: true }));
  expect(button('machine')).toBe(tab);
  expect(address()).toBe('/sandboxes/sbx_1?tab=machine');
});

/** An entry as today's release writes it. */
const oldEntry = (index: number, state: object = {}) => ({
  cmaNavigation: { session: 'session', index },
  ...state,
});

it('keeps the state of an entry from the release before, and its place in the history', async () => {
  window.history.pushState(oldEntry(0), '', '/docs');
  const saved = { viewer: 'viewer-a', scope: 'owned', query: 'plan' };
  const view = open('/artifacts', oldEntry(1, { artifactLibrary: saved, other: 'kept' }));
  expect(screen.getByLabelText('Filter')).toHaveTextContent('plan');
  expect(window.history.state).toMatchObject({ artifactLibrary: saved, other: 'kept' });
  view.unmount();
  open(`/artifacts/${id}`, oldEntry(2));
  const draft = screen.getByLabelText('Draft');

  await traverse(-2);
  await screen.findByRole('dialog');
  fireEvent.click(button('Stay'));
  await waitFor(() => expect(address()).toBe(`/artifacts/${id}`));
  expect(screen.getByLabelText('Draft')).toBe(draft);

  await traverse(-2);
  await screen.findByRole('dialog');
  fireEvent.click(button('Leave without saving'));
  await waitFor(() => expect(page()).toBe('docs'));
  expect(address()).toBe('/docs');
});

it('opens Your usage from the release before over the page that was behind it', async () => {
  const saved = { viewer: 'viewer-a', scope: 'owned', query: 'plan' };
  window.history.pushState(oldEntry(0, { artifactLibrary: saved }), '', '/artifacts?other=1');
  open(
    '/usage?range=7d',
    oldEntry(1, { usageBackground: '/artifacts?other=1', artifactLibrary: saved }),
  );
  expect(router.backgroundRoute).toEqual({ kind: 'artifacts' });
  expect(screen.getByLabelText('Filter')).toHaveTextContent('plan');
  expect(address()).toBe('/usage?range=7d');
  act(() => router.closeUsage?.());
  await waitFor(() => expect(address()).toBe('/artifacts?other=1'));
  expect(page()).toBe('artifacts');
});

it('holds the browser when Back is pressed again while an editor asks', async () => {
  window.history.pushState(null, '', '/docs');
  const view = open('/artifacts', null, false);
  await navigate({ kind: 'agent', agentId: 'agt_1' });
  await navigate(document);
  view.rerender(
    <RouterRoot>
      <Portals />
    </RouterRoot>,
  );
  const draft = screen.getByLabelText('Draft');
  const entries = window.history.length;
  await traverse(-1);
  await screen.findByRole('dialog');
  // The address is that of the page that shows, also after another Back.
  expect(address()).toBe(`/artifacts/${id}`);
  await traverse(-1);
  await waitFor(() => expect(address()).toBe(`/artifacts/${id}`));
  expect(screen.getAllByRole('dialog')).toHaveLength(1);
  fireEvent.click(button('Stay'));
  await waitFor(() => expect(address()).toBe(`/artifacts/${id}`));
  expect(screen.getByLabelText('Draft')).toBe(draft);
  // The router still knows its place: the next page follows, and Back returns from it.
  await navigate(gateway);
  expect(window.history.length).toBe(entries + 1);
  await traverse(-1);
  await waitFor(() => expect([address(), page()]).toEqual([`/artifacts/${id}`, 'document']));
});

/** Whatever the library, the history entry and the console can show. */
function traces(log: readonly (readonly unknown[])[]): string {
  return JSON.stringify([
    address(),
    window.history.state,
    library.state.location,
    library.latestLocation,
    library.history.location,
    log,
  ]);
}

it.each([
  { name: 'on load', arrive: (link: string) => void open(link, null, false) },
  {
    name: 'in an open tab',
    arrive: async (link: string) => {
      open('/docs', null, false);
      await act(async () => {
        window.history.pushState(null, '', link);
        window.dispatchEvent(new PopStateEvent('popstate'));
      });
    },
  },
  {
    name: 'from a link in the application',
    arrive: async (link: string) => {
      open('/docs', null, false);
      await act(async () => openAddress(link));
    },
  },
])('keeps a share token out of the router, the history and the log $name', async ({ arrive }) => {
  const log = (['log', 'info', 'warn', 'error'] as const).map((level) =>
    vi.spyOn(console, level).mockImplementation(() => {}),
  );
  const seen: string[] = [];
  const stop = library.subscribe('onBeforeNavigate', ({ toLocation }) => {
    seen.push(toLocation.href + window.location.hash);
  });
  await arrive(`/artifacts/${id}#token=${token}`);
  expect(page()).toBe('document');
  expect(address()).toBe(`/artifacts/${id}`);
  expect(traces([...log.map(({ mock }) => mock.calls).flat(), seen])).not.toContain(token);
  retainVerifiedHandoffOwner('viewer-a');
  expect(claimDocumentShareToken(id, 'viewer-a')).toBe(token);
  stop();
});

it('goes on after the browser refuses a change, and brings the address up to date', async () => {
  open('/docs');
  const entries = window.history.length;
  vi.useFakeTimers();
  const refused = (['pushState', 'replaceState'] as const).map((name) =>
    vi.spyOn(window.history, name).mockImplementation(() => {
      throw new DOMException('Too many calls', 'SecurityError');
    }),
  );
  await navigate({ kind: 'agent', agentId: 'agt_1' });
  await navigate({ kind: 'sandbox', sandboxId: 'sbx_1' });
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  fireEvent.click(button('overview'));
  expect(button('machine')).toBeVisible();
  expect(address()).toBe('/docs');

  for (const call of refused) call.mockRestore();
  await act(async () => vi.advanceTimersByTime(1000));
  expect(address()).toBe('/sandboxes/sbx_1?tab=machine');
  // The entries the browser refused are one entry, and Back leads to the page before them.
  expect(window.history.length).toBe(entries + 1);
  vi.useRealTimers();
  await navigate(gateway);
  expect(address()).toBe('/event-gateway');
  await traverse(-2);
  expect([address(), page()]).toEqual(['/docs', 'docs']);
});

it('changes an old address in place, so that Back does not meet it again', async () => {
  window.history.pushState(null, '', '/docs');
  open('/settings?range=7d', null, false);
  expect([page(), address()]).toEqual(['usage', '/usage?range=7d']);
  await navigate(gateway);
  await traverse(-1);
  expect(address()).toBe('/usage?range=7d');
  await traverse(-1);
  expect([page(), address()]).toEqual(['docs', '/docs']);
  expect(routePath(router.route)).toBe('/docs');
});
