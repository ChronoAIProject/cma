import { act, render, screen, waitFor } from '@testing-library/react';
import type { ComponentType } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { binding, harness } from './agent/transport/controller.fixture';
import { accessRequests } from './agent/accessRequests';
import { CmaClientProvider } from './api/context';
import { connectionClient } from './connections/client';
import { Console } from './Console';

const renders = vi.hoisted(() => ({ layout: 0, sidebar: 0, conversation: 0 }));
const counted = vi.hoisted(() => (name: keyof typeof renders, Component: unknown) => {
  const Inner = Component as ComponentType<Record<string, unknown>>;
  return function Counted(props: Record<string, unknown>) {
    renders[name] += 1;
    return <Inner {...props} />;
  };
});
vi.mock('./agent/DeliverablePreviewFrame', async (load) => {
  const module = await load<typeof import('./agent/DeliverablePreviewFrame')>();
  return { ...module, DeliverablePreviewFrame: counted('layout', module.DeliverablePreviewFrame) };
});
vi.mock('./shell/Sidebar', async (load) => {
  const module = await load<typeof import('./shell/Sidebar')>();
  return { ...module, Sidebar: counted('sidebar', module.Sidebar) };
});
vi.mock('./agent/MessageStream', async (load) => {
  const module = await load<typeof import('./agent/MessageStream')>();
  return { ...module, MessageStream: counted('conversation', module.MessageStream) };
});
afterEach(() => vi.restoreAllMocks());

const settle = () => act(() => new Promise<void>((resolve) => setTimeout(resolve, 0)));

/** A response that has streamed its first word. */
async function openStreaming() {
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'alice',
    ready: true,
    checked_at: '2026-10-15T00:00:00Z',
    services: [],
  });
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  const agent = harness();
  render(
    <CmaClientProvider client={agent.client}>
      <Console
        user={{
          id: 'alice',
          handle: 'Alice',
          visitor: false,
          capabilities: ['use_own_sandboxes', 'create_sandbox'],
        }}
        route={{ kind: 'agent', agentId: 'agt_1' }}
        authEpoch={1}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
    </CmaClientProvider>,
  );
  await waitFor(() => expect(agent.streaming).toBe(true));
  await screen.findByRole('textbox', { name: 'Message' });

  act(() => agent.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding));
  expect(await screen.findByRole('treeitem', { name: /Working/ })).toBeVisible();
  agent.live('text_delta', 'first ', 1);
  await screen.findByText(/first/);
  await settle();
  return agent;
}

it('streams a response without rendering the page layout or sidebar', async () => {
  const agent = await openStreaming();
  const { layout, sidebar } = renders;
  for (let frame = 0; frame < 50; frame += 1) {
    agent.live('text_delta', `word${frame} `, 1);
    await settle();
  }
  expect(await screen.findByText(/word0 .*word49/)).toBeVisible();
  expect(renders).toMatchObject({ layout, sidebar });

  // The sidebar still follows the turn itself.
  act(() => agent.durable(2, { type: 'turn_completed', turn_sequence: 1 }));
  expect(await screen.findByRole('treeitem', { name: /Turn ended/ })).toBeVisible();
});

it('reads the tab storage only to check the account and transport of each event', async () => {
  const agent = await openStreaming();
  const read = vi.spyOn(Storage.prototype, 'getItem');
  for (let frame = 0; frame < 10; frame += 1) {
    agent.live('text_delta', `word${frame} `, 1);
    await settle();
  }
  expect(await screen.findByText(/word0 .*word9/)).toBeVisible();
  expect(read.mock.calls.length).toBeLessThanOrEqual(20);
});

it('renders frames that arrive together once', async () => {
  const agent = await openStreaming();
  const before = renders.conversation;
  for (let frame = 0; frame < 10; frame += 1) agent.live('text_delta', `word${frame} `, 1);
  // React must schedule these updates itself, as it does outside a test.
  await new Promise<void>((resolve) => setTimeout(resolve, 20));
  await settle();
  expect(await screen.findByText(/word0 .*word9/)).toBeVisible();
  expect(renders.conversation).toBe(before + 1);
});
