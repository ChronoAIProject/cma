import { render, screen } from '@testing-library/react';
import { createClient } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { Console } from './Console';
import { CmaClientProvider } from './api/context';
import { createRestWebClient } from './api/rest';
import { parseRoute } from './routing/router';
import type { AppRoute } from './routing/routes';

const cases: readonly { route: AppRoute; heading: string }[] = [
  { route: { kind: 'retired_profile', pathname: '/marketplace' }, heading: 'Marketplace' },
  {
    route: { kind: 'retired_profile', pathname: '/marketplace/sandbox/sandbox-1' },
    heading: 'Research sandbox',
  },
];

function publicClient() {
  const fetch = vi.fn(async (url: string | URL | Request) => {
    const path = new URL(String(url), 'https://cma.example.test').pathname;
    throw new Error(`Unexpected request after profile retirement: ${path}`);
  });
  const sdk = createClient({ fetch });
  return { client: createRestWebClient(sdk), fetch };
}

it.each(cases)(
  'mounts the real public-client profile route $route.pathname / $heading',
  async ({ route, heading }) => {
    const clients = publicClient();
    render(
      <CmaClientProvider client={clients.client}>
        <Console
          user={{
            id: 'owner',
            handle: 'Owner',
            visitor: false,
            capabilities: ['manage_own_profiles'],
          }}
          route={route}
          onNavigate={vi.fn()}
          onSignOut={vi.fn()}
        />
      </CmaClientProvider>,
    );
    expect(
      await screen.findByRole('heading', { name: 'Configure Agents directly', level: 1 }),
    ).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: heading, level: 1 })).not.toBeInTheDocument();
    expect(clients.fetch.mock.calls.some(([url]) => /profile|marketplace/.test(String(url)))).toBe(
      false,
    );
  },
);

it('does not permit profile management without the public capability', async () => {
  const clients = publicClient();
  render(
    <CmaClientProvider client={clients.client}>
      <Console
        user={{ id: 'visitor', handle: 'Visitor', visitor: true, capabilities: [] }}
        route={{ kind: 'retired_profile', pathname: '/profiles/agent-profiles/agent-1' }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
    </CmaClientProvider>,
  );
  expect(
    await screen.findByRole('heading', { name: 'Configure Agents directly' }),
  ).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Save draft' })).not.toBeInTheDocument();
  expect(clients.fetch.mock.calls.some(([url]) => /profile|marketplace/.test(String(url)))).toBe(
    false,
  );
});

it.each([
  '/profiles',
  '/profiles/agent-profiles/agent-1',
  '/profiles/workspace-profiles/workspace-1',
  '/profiles/sandbox-profiles/sandbox-1',
  '/profiles/event-workers',
  '/profiles/event-workers/worker-1',
])('retires the legacy profile address %s', async (pathname) => {
  const clients = publicClient();
  render(
    <CmaClientProvider client={clients.client}>
      <Console
        user={{
          id: 'owner',
          handle: 'Owner',
          visitor: false,
          capabilities: ['manage_own_profiles'],
        }}
        route={parseRoute(pathname)}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
    </CmaClientProvider>,
  );
  expect(
    await screen.findByRole('heading', { name: 'Configure Agents directly' }),
  ).toBeInTheDocument();
  expect(screen.getByText(/New Sandboxes use the deployed runtime image\./)).toBeInTheDocument();
  expect(clients.fetch.mock.calls.some(([url]) => /profile|marketplace/.test(String(url)))).toBe(
    false,
  );
});
import './test/connectedAccounts';
