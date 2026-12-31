import { act, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { App } from './App';
import { CmaClientProvider } from './api/context';
import { AuthContextProvider } from './auth/context';
import { tabCleanup } from './tabCleanup';
import { createMockAuthProvider } from './test/mock';
import { agentClient } from './test/agent';

const channel = {
  record_id: 'example-record',
  channel_id: 'example-channel',
  version: 1,
  provider: { slug: 'cma_codex', level: 'l2' },
  definition: { name: 'Example channel', sources: [], schema_version: 1 },
  endpoints: {
    custom_event_url: 'https://example.test/events',
    nyxid_callback_url: 'https://example.test/callback',
  },
};

async function show(path: string, width = 1440) {
  window.history.replaceState(null, '', path);
  window.innerWidth = width;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
    width,
    height: 844,
  } as DOMRect);
  const fetcher = vi.fn<typeof fetch>(async (url) => {
    if (url === '/api/event-gateway/auth/session')
      return Response.json({
        authenticated: true,
        subject: 'mock-subject',
        permissions: ['cma-eg:channels:read', 'cma-eg:channels:create'],
        expires_at: 9999999999,
      });
    if (url === '/api/event-gateway/v1/channels') return Response.json({ items: [channel] });
    return Response.json({}, { status: 404 });
  });
  vi.stubGlobal('fetch', fetcher);
  await act(async () => {
    render(
      <AuthContextProvider
        tabCleanup={tabCleanup}
        provider={createMockAuthProvider({ initiallyAuthenticated: true })}
      >
        <CmaClientProvider client={agentClient()}>
          <App />
        </CmaClientProvider>
      </AuthContextProvider>,
    );
    await import('./services/EventGatewayPortal');
  });
  return fetcher;
}

afterEach(() => {
  window.history.replaceState(null, '', '/');
  window.innerWidth = 1440;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it.each(['/console', '/event-gateway/legacy-console'])(
  'opens owners’ channels from %s instead of Page not found (#5863)',
  async (path) => {
    const fetcher = await show(path);
    expect(await screen.findByRole('heading', { name: 'Connect events to action' })).toBeVisible();
    const services = screen.getByRole('navigation', { name: 'Services' });
    expect(within(services).getByRole('link', { name: 'Event Gateway' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    expect(await screen.findByRole('treeitem', { name: /Example channel/ })).toBeVisible();
    expect(screen.queryByRole('heading', { name: 'Page not found' })).not.toBeInTheDocument();
    expect(window.location.pathname).toBe('/event-gateway');
    expect(fetcher).toHaveBeenCalledWith('/api/event-gateway/v1/channels', expect.anything());
  },
);

it.each([1440, 519])(
  'keeps keyboard focus through repeated landing/create/cancel at %i px (#3729)',
  async (width) => {
    const user = userEvent.setup();
    await show('/event-gateway', width);
    await screen.findByRole('region', { name: 'Channel workspace' });
    const create = () =>
      within(screen.getByRole('region', { name: 'Channel workspace' })).getByRole('button', {
        name: 'New channel',
      });
    for (let attempt = 0; attempt < 2; attempt++) {
      act(() => create().focus());
      await user.keyboard('{Enter}');
      const heading = screen.getByRole('heading', { name: 'New channel' });
      expect(heading).toBeVisible();
      expect(heading).toHaveFocus();
      expect(heading.closest('[inert], [hidden], [aria-hidden="true"]')).toBeNull();
      await user.tab();
      expect(screen.getByRole('textbox', { name: 'Channel name' })).toHaveFocus();
      act(() => screen.getByRole('button', { name: 'Cancel' }).focus());
      await user.keyboard('{Enter}');
      expect(create()).toHaveFocus();
    }
  },
);

it('moves focus out of the narrow navigation drawer into New channel (#3729)', async () => {
  const user = userEvent.setup();
  await show('/event-gateway', 519);
  await screen.findByRole('region', { name: 'Channel workspace' });
  act(() => screen.getByRole('button', { name: 'Show navigation' }).focus());
  await user.keyboard('{Enter}');
  const navigation = screen.getByRole('complementary', { name: 'Application navigation' });
  act(() => within(navigation).getByRole('button', { name: 'New channel' }).focus());
  await user.keyboard('{Enter}');
  const heading = screen.getByRole('heading', { name: 'New channel' });
  expect(heading).toBeVisible();
  expect(heading).toHaveFocus();
  expect(heading.closest('[inert], [hidden], [aria-hidden="true"]')).toBeNull();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  act(() => screen.getByRole('button', { name: 'Cancel' }).focus());
  await user.keyboard('{Enter}');
  expect(
    within(screen.getByRole('region', { name: 'Channel workspace' })).getByRole('button', {
      name: 'New channel',
    }),
  ).toHaveFocus();
});
