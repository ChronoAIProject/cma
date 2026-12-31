import {
  ApiError,
  type AnswerDeliverable,
  type AnswerDeliverables,
  type TaskAcceptance,
} from '@cma/client';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { unavailableClient } from '../api/client';
import { AuthContextProvider } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthProvider, AuthState } from '../auth/types';
import { QueryAuthorityEpoch } from '../data/queryIdentity';
import { OwnerMessageStream } from './OwnerMessageStream';
import { MessageStream } from './MessageStream';
import { conversationFromTranscript } from './conversation';
import { deferred } from './AgentSurface.optimistic.fixture';
import { DeliverablePreviewFrame } from './DeliverablePreviewFrame';
import { DeliverablePreviewContext } from './previewSelection';

const item: AnswerDeliverable = {
  id: 'delivery_' + 'a'.repeat(64),
  reference: {
    agent_id: 'agt_fixture',
    name: 'result.txt',
    resource: { kind: 'live_file', path: 'result.txt' },
    media_type: 'text/plain',
    size_bytes: 3,
    sha256: 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
  },
  status: 'ready',
};
const result: AnswerDeliverables = {
  agent_id: 'agt_fixture',
  answer_id: 'event:5',
  turn_sequence: 1,
  items: [item],
};
const base = conversationFromTranscript({ agentId: result.agent_id, throughSeq: 0, turns: [] });
const content = 'The file is ready.\n<!--cma-deliverable:v1:eyJ0ZXN0Ijp0cnVlfQ-->';
const conversation = {
  ...base,
  messages: [
    {
      id: result.answer_id,
      runId: '1',
      role: 'assistant',
      status: 'complete',
      finalAnswer: true,
      content,
    },
  ] satisfies typeof base.messages,
};
const owner: AuthState = {
  status: 'authenticated',
  user: { id: 'owner', handle: 'Fixture', capabilities: [], visitor: false },
};

function setup() {
  const answerDeliverables = vi.fn().mockResolvedValue(result);
  const readAnswerDeliverable = vi.fn();
  const downloadAnswerDeliverable = vi.fn();
  const confirmTaskDelivery = vi.fn();
  const deliverables = {
    answerDeliverables,
    readAnswerDeliverable,
    downloadAnswerDeliverable,
    confirmTaskDelivery,
  };
  const client = { ...unavailableClient, deliverables };
  const onApproval = vi.fn();
  function draw({
    authorized = true,
    recheckingDeliveries = false,
    agentId = result.agent_id,
    viewerId = 'owner',
    epoch = 1,
    source = client,
    history = conversation,
    taskAcceptance = undefined,
    onTaskDeliveryConfirmed = undefined,
  }: {
    authorized?: boolean;
    recheckingDeliveries?: boolean;
    agentId?: string;
    viewerId?: string;
    epoch?: number;
    source?: typeof client;
    history?: typeof conversation;
    taskAcceptance?: TaskAcceptance;
    onTaskDeliveryConfirmed?: () => void;
  } = {}) {
    const recheck = { recheckingDeliveries };
    return (
      <QueryAuthorityEpoch.Provider value={epoch}>
        <OwnerMessageStream
          {...recheck}
          taskAcceptance={taskAcceptance}
          onTaskDeliveryConfirmed={onTaskDeliveryConfirmed}
          authorized={authorized}
          client={source}
          agentId={agentId}
          viewerId={viewerId}
          conversation={{ ...history }}
          onApproval={onApproval}
        />
      </QueryAuthorityEpoch.Provider>
    );
  }
  return { draw, client, ...deliverables };
}

it('keeps the same mounted owner delivery row while proof and metadata renew', async () => {
  const { draw, answerDeliverables } = setup();
  const account = deferred<AuthState>();
  const refreshed = deferred<AnswerDeliverables>();
  const current = vi.fn().mockResolvedValueOnce(owner).mockReturnValueOnce(account.promise);
  const auth: AuthProvider = { current, signIn: async () => {}, signOut: async () => {} };
  const ui = (options?: Parameters<typeof draw>[0]) => (
    <AuthContextProvider tabCleanup={tabCleanup} provider={auth}>
      {draw(options)}
    </AuthContextProvider>
  );
  answerDeliverables.mockResolvedValueOnce(result).mockReturnValueOnce(refreshed.promise);
  const view = render(ui());
  const list = await screen.findByRole('list', { name: 'Answer deliverables' });
  const row = within(list).getByRole('listitem');
  view.rerender(ui());
  expect(answerDeliverables).toHaveBeenCalledTimes(1);
  await act(async () => fireEvent.focus(window));
  expect(current).toHaveBeenCalledTimes(2);
  view.rerender(ui({ authorized: false, recheckingDeliveries: true }));
  expect(screen.queryByRole('list', { name: 'Answer deliverables' })).toBe(list);
  expect(within(list).getByRole('listitem')).toBe(row);
  expect(answerDeliverables).toHaveBeenCalledTimes(1);
  await act(async () => account.resolve(owner));
  expect(answerDeliverables).toHaveBeenCalledTimes(1);
  view.rerender(ui());
  expect(screen.getByRole('list', { name: 'Answer deliverables' })).toBe(list);
  expect(within(list).getByRole('listitem')).toBe(row);
  expect(screen.queryByText('Checking answer deliveries…')).toBeNull();
  expect(answerDeliverables).toHaveBeenCalledTimes(2);
  await act(async () => refreshed.resolve(result));
  expect(screen.getByRole('list', { name: 'Answer deliverables' })).toBe(list);
  expect(within(list).getByRole('listitem')).toBe(row);
  expect(answerDeliverables).toHaveBeenCalledTimes(2);
});

it('keeps an open preview when another answer retries its delivery list', async () => {
  const { draw, answerDeliverables, readAnswerDeliverable, downloadAnswerDeliverable } = setup();
  const nextAnswer = { ...conversation.messages[0]!, id: 'event:9', runId: '2' };
  const history = { ...conversation, messages: [...conversation.messages, nextAnswer] };
  const retryRead = deferred<AnswerDeliverables>();
  const nextList = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockReturnValueOnce(retryRead.promise);
  answerDeliverables.mockImplementation(async (_agentId: string, answerId: string) =>
    answerId === nextAnswer.id ? nextList() : result,
  );
  readAnswerDeliverable.mockResolvedValue({ ...result, item });
  downloadAnswerDeliverable.mockResolvedValue(new TextEncoder().encode('abc'));
  render(
    <DeliverablePreviewFrame
      onPreviewOpen={vi.fn()}
      detailsOpen={false}
      sidebar={null}
      center={draw({ history })}
    />,
  );
  const retry = await screen.findByRole('button', { name: 'Retry deliveries' });
  fireEvent.click(await screen.findByRole('button', { name: 'Preview result.txt' }));
  const preview = await screen.findByRole('complementary', { name: 'Deliverable preview' });
  expect(
    await within(preview).findByRole('textbox', { name: 'Contents of result.txt' }),
  ).toHaveValue('abc');

  fireEvent.click(retry);
  await waitFor(() => expect(nextList).toHaveBeenCalledTimes(2));
  expect(screen.getByRole('complementary', { name: 'Deliverable preview' })).toBe(preview);
  await act(async () => retryRead.resolve({ ...result, answer_id: nextAnswer.id, items: [] }));
  expect(screen.getByRole('complementary', { name: 'Deliverable preview' })).toBe(preview);
});

it('discards delivery state when the owner signs out or the shared proof is withdrawn', async () => {
  const { draw, client, answerDeliverables } = setup();
  const proof = {};
  const shared = (authority?: object) => (
    <MessageStream
      conversation={conversation}
      onApproval={() => {}}
      deliverables={
        authority && {
          agentId: result.agent_id,
          viewerId: 'owner',
          client: client.deliverables,
          authority,
        }
      }
    />
  );
  const view = render(draw());
  const original = await screen.findByRole('list', listName);
  const sharedResult = deferred<AnswerDeliverables>();
  answerDeliverables.mockReturnValueOnce(sharedResult.promise);
  view.rerender(shared(proof));
  expect(screen.queryByRole('list', listName)).toBeNull();
  await act(async () => sharedResult.resolve(result));
  expect(await screen.findByRole('list', listName)).not.toBe(original);
  view.rerender(shared());
  expect(screen.queryByRole('list', listName)).toBeNull();
  const current = vi.fn().mockResolvedValueOnce(owner).mockResolvedValue({ status: 'anonymous' });
  const auth: AuthProvider = { current, signIn: async () => {}, signOut: async () => {} };
  const ui = (options?: Parameters<typeof draw>[0]) => (
    <AuthContextProvider tabCleanup={tabCleanup} provider={auth}>
      {draw(options)}
    </AuthContextProvider>
  );
  view.rerender(ui());
  await screen.findByRole('list', listName);
  view.rerender(ui(paused));
  expect(screen.getByRole('list', listName)).toBeVisible();
  await act(async () => fireEvent.focus(window));
  expect(screen.queryByRole('list', listName)).toBeNull();
});

const required: TaskAcceptance = {
  task_id: 'cmd_task',
  turn_sequence: 1,
  verdict: { status: 'needs_attention', reason: 'required_deliverables_missing' },
  unconfirmed_outputs: [item.reference.resource],
};

const paused = { authorized: false, recheckingDeliveries: true };
const listName = { name: 'Answer deliverables' };
const downloadName = { name: 'Download result.txt' };
const retryName = { name: 'Retry result.txt' };
const requiredName = { name: 'Verify required output' };

it('cancels the first read without fabricating metadata or a retry', async () => {
  const { draw, answerDeliverables } = setup();
  const first = deferred<AnswerDeliverables>();
  const second = deferred<AnswerDeliverables>();
  answerDeliverables.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
  const observations: ((entries: { isIntersecting: boolean }[]) => void)[] = [];
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(observe: (typeof observations)[number]) {
        observations.push(observe);
      }
      observe() {}
      disconnect() {}
    },
  );
  try {
    const view = render(draw());
    act(() => observations.at(-1)?.([{ isIntersecting: true }]));
    await waitFor(() => expect(answerDeliverables).toHaveBeenCalledOnce());
    const signal = answerDeliverables.mock.calls[0]?.[2]?.signal;
    view.rerender(draw(paused));
    expect(signal?.aborted).toBe(true);
    expect(screen.queryByRole('list', listName)).toBeNull();
    expect(screen.queryByText('Deliveries unavailable.')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Retry deliveries' })).toBeNull();
    view.rerender(draw());
    await act(async () => first.resolve(result));
    expect(screen.queryByRole('list', listName)).toBeNull();
    expect(answerDeliverables).toHaveBeenCalledOnce();
    act(() => observations.at(-1)?.([{ isIntersecting: true }]));
    await waitFor(() => expect(answerDeliverables).toHaveBeenCalledTimes(2));
    await act(async () => second.resolve(result));
    expect(screen.getByRole('button', downloadName)).toBeEnabled();
  } finally {
    vi.unstubAllGlobals();
  }
});

it('leaves the paused controls inert and enables confirmation only for the renewed turn and output', async () => {
  const {
    draw,
    answerDeliverables,
    confirmTaskDelivery,
    readAnswerDeliverable,
    downloadAnswerDeliverable,
  } = setup();
  const open = vi.fn();
  const callbacks = { taskAcceptance: required, onTaskDeliveryConfirmed: vi.fn() };
  const unchecked: AnswerDeliverables = { ...result, items: [{ ...item, status: 'unchecked' }] };
  answerDeliverables.mockResolvedValue(unchecked);
  confirmTaskDelivery.mockResolvedValue(required);
  const ui = (options: Parameters<typeof draw>[0]) => (
    <DeliverablePreviewContext.Provider value={{ open, invalidate: vi.fn() }}>
      {draw(options)}
    </DeliverablePreviewContext.Provider>
  );
  const user = userEvent.setup();
  const view = render(ui(callbacks));
  const confirm = await screen.findByRole('button', requiredName);
  const buttons = [
    confirm,
    screen.getByRole('button', { name: 'Preview result.txt' }),
    screen.getByRole('button', downloadName),
    screen.getByRole('button', retryName),
  ];
  view.rerender(ui(paused));
  expect(screen.getByRole('button', requiredName)).toBe(confirm);
  for (const button of buttons) {
    expect(button).toBeDisabled();
    await user.click(button);
    button.focus();
    await user.keyboard('{Enter}[Space]');
  }
  for (const action of [
    open,
    confirmTaskDelivery,
    readAnswerDeliverable,
    downloadAnswerDeliverable,
  ])
    expect(action).not.toHaveBeenCalled();

  view.rerender(
    ui({
      ...callbacks,
      taskAcceptance: { ...required, turn_sequence: 10 },
    }),
  );
  await waitFor(() => expect(screen.getByRole('button', downloadName)).toBeEnabled());
  expect(screen.queryByRole('button', requiredName)).toBeNull();
  view.rerender(
    ui({
      ...callbacks,
      taskAcceptance: {
        ...required,
        unconfirmed_outputs: [{ kind: 'live_file', path: 'other.txt' }],
      },
    }),
  );
  expect(screen.queryByRole('button', requiredName)).toBeNull();
  view.rerender(ui(callbacks));
  await user.click(screen.getByRole('button', requiredName));
  await waitFor(() => expect(callbacks.onTaskDeliveryConfirmed).toHaveBeenCalledOnce());
  expect(confirmTaskDelivery).toHaveBeenCalledExactlyOnceWith(
    result.agent_id,
    result.answer_id,
    item.id,
    required.task_id,
    expect.anything(),
  );

  const verification = deferred<{ item: AnswerDeliverable }>();
  readAnswerDeliverable.mockReturnValueOnce(verification.promise);
  await waitFor(() => expect(screen.getByRole('button', retryName)).toBeEnabled());
  await user.click(screen.getByRole('button', retryName));
  await waitFor(() => expect(readAnswerDeliverable).toHaveBeenCalledOnce());
  const preview = screen.getByRole('button', { name: 'Preview result.txt' });
  expect(preview).toBeEnabled();
  await user.click(preview);
  expect(open).toHaveBeenCalledWith(expect.objectContaining({ answerId: result.answer_id }));
  await act(async () => verification.resolve({ item }));
});

const nextTask = { taskAcceptance: { ...required, task_id: 'cmd_next_task' } };

const lateDeliveryCases = [
  { kind: 'download', boundary: paused, description: 'the Agent proof is lost' },
  { kind: 'verify', boundary: paused, description: 'the Agent proof is lost' },
  { kind: 'confirm', boundary: paused, description: 'the Agent proof is lost' },
  { kind: 'confirm', boundary: nextTask, description: 'the required task changes' },
] as const;

it.each(lateDeliveryCases)(
  'discards late $kind work when $description',
  async ({ kind, boundary }) => {
    const {
      draw,
      answerDeliverables,
      confirmTaskDelivery,
      readAnswerDeliverable,
      downloadAnswerDeliverable,
    } = setup();
    const late = deferred<unknown>();
    const save = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
    const onTaskDeliveryConfirmed = vi.fn();
    const callbacks = { taskAcceptance: required, onTaskDeliveryConfirmed };
    const unchecked: AnswerDeliverables = { ...result, items: [{ ...item, status: 'unchecked' }] };
    answerDeliverables.mockResolvedValue(unchecked);
    const { action, button, signalPosition } = {
      download: { action: downloadAnswerDeliverable, button: downloadName, signalPosition: 3 },
      verify: { action: readAnswerDeliverable, button: retryName, signalPosition: 3 },
      confirm: { action: confirmTaskDelivery, button: requiredName, signalPosition: 4 },
    }[kind];
    action.mockReturnValue(late.promise);
    try {
      const view = render(draw(callbacks));
      const trigger = await screen.findByRole('button', button);
      fireEvent.click(trigger);
      await waitFor(() => expect(action).toHaveBeenCalledOnce());
      const signal = action.mock.calls[0]?.[signalPosition]?.signal;
      expect(signal?.aborted).toBe(false);
      if (kind !== 'confirm') {
        view.rerender(draw({ ...callbacks, ...nextTask }));
        expect(signal?.aborted).toBe(false);
      }
      view.rerender(draw({ ...callbacks, ...boundary }));
      expect(signal?.aborted).toBe(true);
      expect(screen.getByRole('button', button)).toBe(trigger);
      view.rerender(draw(callbacks));
      await waitFor(() => expect(screen.getByRole('button', downloadName)).toBeEnabled());
      await act(async () => {
        if (kind === 'verify') late.reject(new Error('Old proof'));
        else late.resolve(kind === 'download' ? new Blob(['abc']) : required);
      });
      expect(screen.queryByText('Verification failed; retry')).toBeNull();
      expect(save).not.toHaveBeenCalled();
      expect(onTaskDeliveryConfirmed).not.toHaveBeenCalled();
      expect(action).toHaveBeenCalledOnce();
    } finally {
      save.mockRestore();
    }
  },
);

it('discards cached rows at owner, epoch, Agent, source, answer, marker and absent-access boundaries', async () => {
  const { draw, client, answerDeliverables } = setup();
  const changedAnswer = {
    ...conversation,
    messages: conversation.messages.map((message) => ({ ...message, id: 'event:6' })),
  };
  const withoutMarker = {
    ...conversation,
    messages: conversation.messages.map((message) => ({ ...message, content: 'Ordinary answer' })),
  };
  const otherSource = { ...client, deliverables: { ...client.deliverables } };
  const view = render(draw());
  let previous = await screen.findByRole('list', listName);
  for (const boundary of [
    { viewerId: 'another-owner' },
    { epoch: 2 },
    { agentId: 'agt_other' },
    { source: otherSource },
    { history: changedAnswer },
    { history: withoutMarker },
    { authorized: false, recheckingDeliveries: false },
  ]) {
    const pending = deferred<AnswerDeliverables>();
    answerDeliverables.mockReturnValue(pending.promise);
    view.rerender(draw(boundary));
    expect(screen.queryByRole('list', listName)).toBeNull();
    view.rerender(draw());
    expect(screen.queryByRole('list', listName)).toBeNull();
    await act(async () => pending.resolve(result));
    const current = await screen.findByRole('list', listName);
    expect(current).not.toBe(previous);
    previous = current;
  }
});

it('replaces a row override with fresh metadata and clears on empty or refused results', async () => {
  const { draw, answerDeliverables, readAnswerDeliverable } = setup();
  answerDeliverables.mockResolvedValue({ ...result, items: [{ ...item, status: 'unchecked' }] });
  readAnswerDeliverable.mockResolvedValue({ ...result, item: { ...item, status: 'changed' } });
  const view = render(draw());
  const list = await screen.findByRole('list', listName);
  const row = within(list).getByRole('listitem');
  fireEvent.click(screen.getByRole('button', retryName));
  expect(await screen.findByText('File changed since this answer')).toBeVisible();
  const refresh = deferred<AnswerDeliverables>();
  answerDeliverables.mockReturnValueOnce(refresh.promise);
  view.rerender(draw(paused));
  view.rerender(draw());
  expect(within(list).getByRole('listitem')).toBe(row);
  expect(screen.getByText('File changed since this answer')).toBeVisible();
  await act(async () => refresh.resolve(result));
  expect(within(list).getByRole('listitem')).toBe(row);
  expect(screen.getByText('Ready to download')).toBeVisible();
  for (const unavailable of ['empty', 'refused']) {
    const stale = deferred<AnswerDeliverables>();
    const newest = deferred<AnswerDeliverables>();
    answerDeliverables.mockReturnValueOnce(stale.promise).mockReturnValueOnce(newest.promise);
    view.rerender(draw(paused));
    view.rerender(draw());
    view.rerender(draw(paused));
    view.rerender(draw());
    await act(async () => {
      if (unavailable === 'refused') newest.reject(new ApiError(403, 'forbidden'));
      else newest.resolve({ ...result, items: [] });
    });
    expect(screen.queryByRole('list', listName)).toBeNull();
    await act(async () => stale.resolve(result));
    expect(screen.queryByRole('list', listName)).toBeNull();
    answerDeliverables.mockResolvedValue(result);
    view.rerender(draw(paused));
    view.rerender(draw());
    await screen.findByRole('list', listName);
  }
});
