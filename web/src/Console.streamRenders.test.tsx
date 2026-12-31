import { act, render, screen } from '@testing-library/react';
import type { ComponentType } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { binding, harness } from './agent/transport/controller.fixture';
import { accessRequests } from './agent/accessRequests';
import { CmaClientProvider } from './api/context';
import { connectionClient } from './connections/client';
import { Console } from './Console';
import { prepareAgentRoute } from './test/renderAgentRoute';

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
beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

// Fake time keeps the result independent of how busy the machine is.
const settle = () => act(() => vi.advanceTimersByTimeAsync(0));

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
  await prepareAgentRoute();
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
  await act(async () => vi.dynamicImportSettled());
  await settle();
  expect(agent.streaming).toBe(true);
  expect(screen.getByRole('textbox', { name: 'Message' })).toBeVisible();

  agent.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding);
  await settle();
  expect(screen.getByRole('treeitem', { name: /Working/ })).toBeVisible();
  agent.live('text_delta', 'first ', 1);
  await settle();
  expect(screen.getByText(/first/)).toBeVisible();
  return agent;
}

it('streams a response without rendering the page layout or sidebar', async () => {
  const agent = await openStreaming();
  const { layout, sidebar } = renders;
  for (let frame = 0; frame < 50; frame += 1) {
    agent.live('text_delta', `word${frame} `, 1);
    await settle();
    expect(screen.getByText(/first/)).toHaveTextContent(`word${frame}`);
  }
  expect(screen.getByText(/word0 .*word49/)).toBeVisible();
  expect(renders).toMatchObject({ layout, sidebar });

  // The sidebar still follows the turn itself.
  agent.durable(2, { type: 'turn_completed', turn_sequence: 1 });
  await settle();
  expect(screen.getByRole('treeitem', { name: /Turn ended/ })).toBeVisible();
});

it('reads the tab storage only to check the account and transport of each event', async () => {
  const agent = await openStreaming();
  const read = vi.spyOn(Storage.prototype, 'getItem');
  for (let frame = 0; frame < 10; frame += 1) {
    agent.live('text_delta', `word${frame} `, 1);
    await settle();
  }
  expect(screen.getByText(/word0 .*word9/)).toBeVisible();
  expect(read.mock.calls.length).toBeLessThanOrEqual(20);
});

it('renders frames that arrive together once', async () => {
  const agent = await openStreaming();
  const before = renders.conversation;
  for (let frame = 0; frame < 10; frame += 1) agent.live('text_delta', `word${frame} `, 1);
  // React must schedule these updates itself, as it does outside a test.
  await vi.waitFor(() => expect(screen.getByText(/word0 .*word9/)).toBeVisible());
  await settle();
  expect(renders.conversation).toBe(before + 1);
});
