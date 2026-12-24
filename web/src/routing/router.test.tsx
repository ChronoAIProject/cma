import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { registerNavigationGuard, type NavigationConfirmation } from './navigationGuard';
import { changeSearch, onArrival, openAddress } from './navigation';
import { RouterRoot } from './RouterRoot';
import { routePath, sandboxRoute, type AppRoute } from './routes';
import { useAppRouter, usePageSearch } from './useRouter';

const address = () => window.location.pathname + window.location.search + window.location.hash;
const sandbox: AppRoute = { kind: 'sandbox', sandboxId: 'sbx_1' };
const gateway: AppRoute = { kind: 'event_gateway' };

const mounted = () =>
  renderHook(
    () => {
      const [search, setSearch] = usePageSearch(sandboxRoute);
      const { route, navigate } = useAppRouter();
      return { route, navigate, search, setSearch };
    },
    { wrapper: RouterRoot },
  );

function traverse(delta: number) {
  return act(async () => {
    const arrived = new Promise((resolve) =>
      window.addEventListener('popstate', resolve, { once: true }),
    );
    window.history.go(delta);
    await arrived;
  });
}

beforeEach(() => window.history.pushState(null, '', '/sandboxes/sbx_1'));
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it.each([
  { alias: '/console', kind: 'event_gateway' },
  { alias: '/event-gateway/legacy-console', kind: 'event_gateway' },
  { alias: '/developer', kind: 'docs' },
  { alias: '/settings', kind: 'usage' },
  { alias: '/settings/general', kind: 'usage' },
  { alias: '/settings/usage', kind: 'usage' },
])('replaces $alias with the address of its page', async ({ alias, kind }) => {
  const { result } = mounted();
  const entries = window.history.length;
  act(() => window.history.pushState({ other: 'kept' }, '', alias + '?other=1#part'));
  await traverse(-1);
  await traverse(1);
  expect(result.current.route).toEqual({ kind });
  expect(address()).toBe(routePath(result.current.route) + '?other=1#part');
  expect(window.history.state.other).toBe('kept');
  expect(window.history.length).toBe(entries + 1);
});

it('keeps the route while only the search of its page changes', () => {
  const { result } = mounted();
  const { route } = result.current;
  act(() => result.current.setSearch({ tab: 'machine' }));
  expect(result.current.search).toEqual({ tab: 'machine', hash: '' });
  expect(result.current.route).toBe(route);
  act(() => result.current.navigate(sandbox));
  expect(result.current.route).toEqual(route);
  expect(result.current.route).not.toBe(route);
});

it('gives a page that has lost the address the values it was left with, and no write', () => {
  const { result } = mounted();
  act(() => result.current.setSearch({ tab: 'machine' }));
  const { search, setSearch } = result.current;
  act(() => result.current.navigate(gateway));
  act(() => window.history.replaceState(window.history.state, '', '/event-gateway?tab=tools'));
  act(() => setSearch({ tab: 'overview' }));
  act(() => result.current.setSearch({ tab: 'overview' }));
  expect(result.current.search).toBe(search);
  expect(address()).toBe('/event-gateway?tab=tools');
});

it('rejects a late change from the page of another Sandbox', () => {
  const { result } = mounted();
  const late = result.current.setSearch;
  act(() => result.current.navigate({ kind: 'sandbox', sandboxId: 'sbx_2' }));
  act(() => late({ tab: 'tools' }));
  expect(address()).toBe('/sandboxes/sbx_2');
  act(() => result.current.setSearch({ tab: 'tools' }));
  expect(address()).toBe('/sandboxes/sbx_2?tab=tools');
});

it('returns to the page of an earlier visit with the search it was left with', () => {
  const { result } = mounted();
  act(() => result.current.setSearch({ tab: 'machine', hash: 'workspaces' }));
  const left = result.current.route;
  act(() => result.current.navigate(gateway));
  act(() => result.current.navigate(left, { restore: true }));
  expect(address()).toBe('/sandboxes/sbx_1?tab=machine');
  act(() => result.current.navigate(left));
  expect(address()).toBe('/sandboxes/sbx_1');
  expect(result.current.search.tab).toBe('overview');
});

it('shows the tab each visit to one Sandbox has in its address', async () => {
  const { result } = mounted();
  act(() => result.current.setSearch({ tab: 'machine' }));
  act(() => result.current.navigate(sandbox));
  expect(result.current.search.tab).toBe('overview');
  await traverse(-1);
  expect(result.current.search.tab).toBe('machine');
});

it('opens a page with its search once leaving is confirmed', async () => {
  const { result } = mounted();
  let confirmation: NavigationConfirmation | undefined;
  let remove = () => {};
  act(() => {
    remove = registerNavigationGuard({
      leaves: () => true,
      showConfirmation: (next) => {
        confirmation = next;
      },
    });
  });
  act(() =>
    result.current.navigate(
      { kind: 'sandbox', sandboxId: 'sbx_2' },
      { search: { hash: 'progress' } },
    ),
  );
  expect(address()).toBe('/sandboxes/sbx_1');
  await act(async () => confirmation?.leave());
  expect(address()).toBe('/sandboxes/sbx_2#progress');
  act(() => remove());
});

it('reads the page behind Your usage from the address it returns to', () => {
  window.history.replaceState(
    { usageBackground: '/sandboxes/sbx_1?tab=machine' },
    '',
    '/usage?tab=tools',
  );
  const { result } = mounted();
  expect(result.current.search.tab).toBe('machine');
  act(() => result.current.setSearch({ tab: 'overview' }));
  expect(address()).toBe('/usage?tab=tools');
});

it('keeps an old value in the address until its page shows', () => {
  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=activity');
  const { unmount } = renderHook(() => useAppRouter());
  expect(address()).toBe('/sandboxes/sbx_1?tab=activity');
  unmount();
  const { result } = mounted();
  expect(result.current.search).toEqual({ tab: 'overview', hash: 'progress' });
  expect(address()).toBe('/sandboxes/sbx_1#progress');
});

it('follows the page when the browser refuses to change the address', () => {
  const { result } = mounted();
  const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
  const refused = vi.spyOn(window.history, 'replaceState').mockImplementation(() => {
    throw new DOMException('Fixture refused the change');
  });
  act(() => result.current.setSearch({ tab: 'tools' }));
  expect(result.current.search.tab).toBe('tools');
  expect(address()).toBe('/sandboxes/sbx_1');
  expect(warning).toHaveBeenCalledOnce();
  refused.mockRestore();
  act(() => result.current.setSearch({ tab: 'machine' }));
  expect(address()).toBe('/sandboxes/sbx_1?tab=machine');
});

it('reads the browser again after nothing has listened', () => {
  const first = mounted();
  first.unmount();
  window.history.replaceState(null, '', '/sandboxes/sbx_3?tab=tools');
  const { result } = mounted();
  expect(result.current.route).toEqual({ kind: 'sandbox', sandboxId: 'sbx_3' });
  expect(result.current.search.tab).toBe('tools');
});

it('reports each arrival once, and neither a change in place nor a Back that is cancelled', async () => {
  const { result } = mounted();
  const arrived = vi.fn();
  const stop = onArrival(arrived);
  act(() => result.current.setSearch({ tab: 'machine' }));
  expect(arrived).not.toHaveBeenCalled();
  act(() => result.current.navigate(gateway));
  expect(arrived).toHaveBeenCalledTimes(1);

  let confirmation: NavigationConfirmation | undefined;
  let unguard = () => {};
  act(() => {
    unguard = registerNavigationGuard({
      leaves: () => true,
      showConfirmation: (next) => {
        confirmation = next;
      },
    });
  });
  window.history.back();
  await vi.waitFor(() => expect(confirmation).toBeDefined());
  await act(async () => confirmation?.stay());
  expect(address()).toBe('/event-gateway');
  expect(arrived).toHaveBeenCalledTimes(1);
  act(() => unguard());

  // The page may take the part out of the address before the browser reports the change again.
  act(() => result.current.navigate(sandbox));
  expect(arrived).toHaveBeenCalledTimes(2);
  const remove = onArrival(() => changeSearch(sandboxRoute, { hash: '' }, '/sandboxes/sbx_1'));
  act(() => {
    window.location.hash = '#part';
  });
  await vi.waitFor(() => expect(arrived).toHaveBeenCalledTimes(3));
  expect(address()).toBe('/sandboxes/sbx_1');
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(arrived).toHaveBeenCalledTimes(3);
  remove();
  stop();
  act(() => result.current.navigate(gateway));
  expect(arrived).toHaveBeenCalledTimes(3);
});

it('opens an address with its fragment in the application, and without one by the browser', () => {
  const app = renderHook(() => useAppRouter());
  act(() => openAddress('/sandboxes/sbx_2?tab=machine&other=1#workspaces'));
  expect(app.result.current.route).toEqual({ kind: 'sandbox', sandboxId: 'sbx_2' });
  expect(address()).toBe('/sandboxes/sbx_2?tab=machine&other=1#workspaces');
  act(() => openAddress('/usage'));
  expect(app.result.current.backgroundRoute).toEqual({ kind: 'sandbox', sandboxId: 'sbx_2' });
  app.unmount();

  const assign = vi.fn();
  vi.stubGlobal('location', { ...window.location, assign });
  openAddress('/docs#part');
  expect(assign).toHaveBeenCalledExactlyOnceWith('/docs#part');
});
