import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import type { AgentEvent, AgentLiveEvent, AgentTranscript, ResourcePage } from '../api/types';
import {
  detail,
  fixture,
  sharedHistoryEvents,
  sharedHistoryTranscript,
} from './sharedAgentFixture';
import { hydrateSharedAgent, loadSharedAgent } from '../resources/loadSharedAgent';

export function registerSharedAgentReplayCases() {
  it('retains new live messages and resolved controls when older rich history finishes late', async () => {
    let finish!: (page: ResourcePage<AgentEvent, number>) => void;
    let onEvent!: (event: AgentLiveEvent) => void;
    const test = fixture(['view_details', 'view_history', 'interact', 'resolve_approval'], {
      readAgentTranscript: async () => sharedHistoryTranscript,
      readAgentEvents: () => new Promise((resolve) => (finish = resolve)),
      replayAgent: (_id, options) => {
        onEvent = options.onEvent;
        return new Promise(() => {});
      },
    });
    test.show();
    await screen.findByText('The repository is ready.');
    await waitFor(() => expect(onEvent).toBeDefined());
    await act(async () => {
      onEvent({ type: 'RUN_STARTED', runId: '9', threadId: 'agt_1', cursor: 9 });
      onEvent({
        type: 'TEXT_MESSAGE_START',
        runId: '9',
        threadId: 'agt_1',
        cursor: 10,
        messageId: 'msg_10',
        role: 'user',
      });
      onEvent({
        type: 'TEXT_MESSAGE_CONTENT',
        runId: '9',
        threadId: 'agt_1',
        messageId: 'msg_10',
        delta: 'A new message during history loading.',
      });
      onEvent({
        type: 'TEXT_MESSAGE_CONTENT',
        runId: '9',
        threadId: 'agt_1',
        messageId: 'live-answer',
        delta: 'A new live answer',
        'cma:live': true,
      });
      onEvent({
        type: 'STATE_DELTA',
        runId: '9',
        threadId: 'agt_1',
        cursor: 11,
        delta: [
          {
            op: 'add',
            path: '/pendingApprovals/new-approval',
            value: { id: 'new-approval', reason: 'New approval' },
          },
        ],
      });
      onEvent({
        type: 'STATE_DELTA',
        runId: '9',
        threadId: 'agt_1',
        cursor: 12,
        delta: [{ op: 'remove', path: '/pendingApprovals/new-approval' }],
      });
    });
    expect(screen.getByText('A new live answer')).toBeInTheDocument();
    await act(async () =>
      finish({
        items: [
          ...sharedHistoryEvents,
          {
            seq: 9,
            appendedAt: detail.created_at,
            kind: { type: 'turn_started', turn_sequence: 9 },
          },
          {
            seq: 10,
            appendedAt: detail.created_at,
            kind: { type: 'owner_message', content: 'A new message during history loading.' },
          },
        ],
      }),
    );
    expect(screen.getAllByText('A new message during history loading.')).toHaveLength(1);
    expect(screen.getAllByText('A new live answer')).toHaveLength(1);
    const process = screen.getAllByRole('button', { name: 'View activity' })[0]!;
    expect(process).toHaveAttribute('aria-expanded', 'false');
    await userEvent.click(process);
    expect(process).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('dialog', { name: 'Activity' })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Step 1 Completed' }));
    expect(screen.getByText('Read files', { selector: 'pre' })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('button', { name: 'Allow' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Stop response' })).toBeEnabled();
    await act(async () =>
      onEvent({
        type: 'TEXT_MESSAGE_CONTENT',
        runId: '9',
        threadId: 'agt_1',
        messageId: 'live-answer',
        delta: ' continues.',
        'cma:live': true,
      }),
    );
    expect(screen.getByText('A new live answer continues.')).toBeInTheDocument();
  });

  it('allows sending beside the shared transcript while rich history rebuilds without historical Thinking', async () => {
    vi.useFakeTimers();
    let finish!: (page: ResourcePage<AgentEvent, number>) => void;
    const remaining = new Promise<ResourcePage<AgentEvent, number>>((resolve) => {
      finish = resolve;
    });
    const readAgentEvents = vi
      .fn()
      .mockResolvedValueOnce({ items: sharedHistoryEvents.slice(0, 4), next: 4 })
      .mockReturnValueOnce(remaining);
    const replayAgent = vi.fn(() => new Promise<void>(() => {}));
    const test = fixture(['view_details', 'view_history', 'interact', 'resolve_approval'], {
      readAgentTranscript: async () => sharedHistoryTranscript,
      readAgentEvents,
      replayAgent,
    });
    const shown = test.show();
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(screen.getByText('The repository is ready.')).toBeInTheDocument();
    expect(readAgentEvents).toHaveBeenCalledTimes(2);
    expect(document.querySelector('.active-thinking')).not.toBeInTheDocument();
    expect(screen.queryByText('Read files')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Allow' })).not.toBeInTheDocument();
    const composer = screen.getByRole('textbox', { name: 'Message' });
    fireEvent.change(composer, { target: { value: 'Continue before older activity arrives.' } });
    expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
    fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(test.fetch.mock.calls.filter(([url]) => String(url).endsWith('/input'))).toHaveLength(1);
    expect(composer).toHaveValue('');
    expect(replayAgent).toHaveBeenCalledWith('agt_1', expect.objectContaining({ after: 8 }));
    expect(readAgentEvents.mock.calls.map((call) => call[1].cursor)).toEqual([0, 4]);
    // Rich history is independent of the bounded initial authorization read.
    await act(() => vi.advanceTimersByTimeAsync(16_000));
    expect(screen.getByText('The repository is ready.')).toBeInTheDocument();
    expect(
      screen.queryByText(/Current resource access could not be checked/),
    ).not.toBeInTheDocument();
    await act(async () => finish({ items: sharedHistoryEvents.slice(4) }));
    expect(replayAgent).toHaveBeenCalledWith('agt_1', expect.objectContaining({ after: 8 }));
    expect(screen.getAllByText('The repository is ready.')).toHaveLength(1);
    expect(document.querySelector('.active-thinking, .is-arriving')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Allow' })).not.toBeInTheDocument();
    const refresh = vi
      .spyOn(test.web, 'readAgentTranscript')
      .mockImplementationOnce(() => new Promise(() => {}));
    await act(() => vi.advanceTimersByTimeAsync(14_000));
    expect(refresh).not.toHaveBeenCalled();
    expect(screen.getByText('The repository is ready.')).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
    shown.unmount();
  });

  it('preserves a new turn admitted after the transcript snapshot when selecting the replay cursor', async () => {
    const test = fixture();
    test.web.readAgentTranscript = async () => sharedHistoryTranscript;
    const snapshot = await loadSharedAgent(
      test.web,
      test.sdk,
      'agt_1',
      new AbortController().signal,
    );
    test.web.readAgentEvents = async () => ({
      items: [
        ...sharedHistoryEvents,
        { seq: 9, appendedAt: detail.created_at, kind: { type: 'turn_started', turn_sequence: 9 } },
        {
          seq: 10,
          appendedAt: detail.created_at,
          kind: { type: 'owner_message', content: 'Continue.' },
        },
      ],
    });
    const conversation = await hydrateSharedAgent(
      test.web,
      test.sdk,
      snapshot.value,
      new AbortController().signal,
    );
    expect(conversation.cursor).toBe(10);
    expect(conversation.activeRunId).toBe('9');
    expect(conversation.messages.map((message) => message.content)).toEqual([
      'Inspect this repository.',
      'The repository is ready.',
      'Continue.',
    ]);
  });

  it('retains hydrated tools, approvals, live text and the composer across unchanged access refreshes', async () => {
    vi.useFakeTimers();
    let onEvent: ((event: AgentLiveEvent) => void) | undefined;
    const streams: AbortSignal[] = [];
    const replayAgent = vi.fn((_id, options) => {
      onEvent = options.onEvent;
      streams.push(options.signal);
      return new Promise<void>(() => {});
    });
    const readAgentEvents = vi.fn().mockResolvedValueOnce({
      items: [
        ...sharedHistoryEvents,
        { seq: 9, appendedAt: detail.created_at, kind: { type: 'turn_started', turn_sequence: 9 } },
        {
          seq: 10,
          appendedAt: detail.created_at,
          kind: { type: 'owner_message', content: 'Continue.' },
        },
        {
          seq: 11,
          appendedAt: detail.created_at,
          kind: { type: 'approval_requested', approval_id: 'current', action: 'Current command' },
        },
      ],
    });
    const readAgentTranscript = vi.fn(async () => ({
      ...sharedHistoryTranscript,
      throughSeq: 11,
      turns: [
        ...sharedHistoryTranscript.turns,
        {
          turnSequence: 9,
          startedAt: detail.created_at,
          ownerMessage: 'Continue.',
          agentMessages: [],
          messages: [
            {
              sequence: 10,
              role: 'user' as const,
              content: 'Continue.',
              appendedAt: detail.created_at,
            },
          ],
          outcome: { type: 'active' },
        },
      ],
    }));
    const test = fixture(['view_details', 'view_history', 'interact', 'resolve_approval'], {
      readAgentTranscript,
      readAgentEvents,
      replayAgent,
    });
    const shown = test.show();
    await act(() => vi.advanceTimersByTimeAsync(0));
    await act(async () =>
      onEvent?.({
        type: 'TEXT_MESSAGE_CONTENT',
        runId: '9',
        threadId: 'agt_1',
        messageId: 'shared-live',
        delta: 'A live partial answer',
        'cma:live': true,
      }),
    );
    const composer = screen.getByRole('textbox', { name: 'Message' });
    fireEvent.change(composer, { target: { value: 'Keep this draft' } });
    const process = screen.getAllByRole('button', { name: 'View activity' })[0]!;
    expect(process).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(process);
    expect(process).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('dialog', { name: 'Activity' })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Step 1 Completed' }));
    expect(screen.getByText('Read files', { selector: 'pre' })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.getByRole('button', { name: 'Allow' })).toBeEnabled();
    expect(screen.queryByRole('button', { name: 'Stop response' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Queue message' })).toBeEnabled();
    // Any redundant rich-history reload would remain pending and expose a reset.
    readAgentEvents.mockImplementation(() => new Promise(() => {}));
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(readAgentTranscript).toHaveBeenCalledOnce();
    expect(readAgentEvents).toHaveBeenCalledOnce();
    expect(replayAgent).toHaveBeenCalledOnce();
    expect(streams[0]?.aborted).toBe(false);
    expect(screen.getByText('A live partial answer')).toBeInTheDocument();
    expect(screen.getAllByRole('button', { name: 'View activity' })[0]).toBe(process);
    expect(screen.getByRole('button', { name: 'Allow' })).toBeEnabled();
    expect(screen.queryByRole('button', { name: 'Stop response' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Queue message' })).toBeEnabled();
    expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
    expect(composer).toHaveValue('Keep this draft');
    await act(async () =>
      onEvent?.({
        type: 'TEXT_MESSAGE_CONTENT',
        runId: '9',
        threadId: 'agt_1',
        messageId: 'shared-live',
        delta: ' continues.',
        'cma:live': true,
      }),
    );
    expect(screen.getByText('A live partial answer continues.')).toBeInTheDocument();
    test.state.policy += 1;
    test.state.capabilities = ['view_details', 'view_history'];
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(streams[0]?.aborted).toBe(true);
    expect(screen.queryByText('A live partial answer continues.')).not.toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: 'Activity' })).not.toBeInTheDocument();
    expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
    shown.unmount();
  });

  it('repairs a partially delivered durable message before reconnecting a cleanly ended stream', async () => {
    vi.useFakeTimers();
    let finish!: () => void;
    const streams: AbortSignal[] = [];
    const replayAgent = vi.fn((_id, options) => {
      streams.push(options.signal);
      if (streams.length === 1) {
        options.onEvent({ type: 'RUN_STARTED', runId: '9', threadId: 'agt_1', cursor: 9 });
        options.onEvent({
          type: 'TEXT_MESSAGE_START',
          runId: '9',
          threadId: 'agt_1',
          cursor: 10,
          messageId: 'msg_10',
          role: 'user',
        });
        options.onEvent({
          type: 'TEXT_MESSAGE_CONTENT',
          runId: '9',
          threadId: 'agt_1',
          cursor: 10,
          messageId: 'msg_10',
          delta: 'Continue after',
        });
      }
      return new Promise<void>((resolve) => {
        if (streams.length === 1) finish = resolve;
      });
    });
    const afterDisconnect: AgentTranscript = {
      ...sharedHistoryTranscript,
      throughSeq: 10,
      turns: [
        ...sharedHistoryTranscript.turns,
        {
          turnSequence: 9,
          startedAt: detail.created_at,
          ownerMessage: 'Continue after the stream ended.',
          agentMessages: [],
          messages: [
            {
              sequence: 10,
              role: 'user',
              content: 'Continue after the stream ended.',
              appendedAt: detail.created_at,
            },
          ],
          outcome: { type: 'active' },
        },
      ],
    };
    const readAgentEvents = vi.fn().mockResolvedValue({ items: sharedHistoryEvents });
    const readAgentTranscript = vi
      .fn()
      .mockResolvedValueOnce(sharedHistoryTranscript)
      .mockResolvedValue(afterDisconnect);
    const test = fixture(['view_details', 'view_history', 'interact'], {
      readAgentTranscript,
      readAgentEvents,
      replayAgent,
    });
    const shown = test.show();
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(replayAgent).toHaveBeenCalledWith('agt_1', expect.objectContaining({ after: 8 }));
    expect(screen.getByText('Continue after')).toBeInTheDocument();
    await act(async () => finish());
    await act(() => vi.advanceTimersByTimeAsync(4_999));
    expect(replayAgent).toHaveBeenCalledOnce();
    expect(screen.getByText('The repository is ready.')).toBeInTheDocument();
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(readAgentTranscript).toHaveBeenCalledTimes(2);
    expect(readAgentEvents).toHaveBeenCalledTimes(2);
    expect(replayAgent).toHaveBeenCalledTimes(2);
    expect(replayAgent).toHaveBeenLastCalledWith('agt_1', expect.objectContaining({ after: 10 }));
    expect(streams[0]?.aborted).toBe(true);
    expect(streams[1]?.aborted).toBe(false);
    expect(screen.getByText('Continue after the stream ended.')).toBeInTheDocument();
    expect(screen.getAllByText('The repository is ready.')).toHaveLength(1);
    shown.unmount();
  });

  it('applies shared live events only for the current Agent after rich history is ready', async () => {
    let onEvent: ((event: AgentLiveEvent) => void) | undefined;
    const test = fixture(['view_details', 'view_history'], {
      replayAgent: (_id, options) => {
        onEvent = options.onEvent;
        return new Promise(() => {});
      },
    });
    test.show();
    await waitFor(() => expect(onEvent).toBeDefined());
    await act(async () => {
      onEvent?.({ type: 'RUN_STARTED', runId: '5', threadId: 'agt_1', cursor: 5 });
      onEvent?.({
        type: 'TEXT_MESSAGE_CONTENT',
        runId: '5',
        threadId: 'agt_foreign',
        messageId: 'foreign',
        delta: 'A different Agent',
        'cma:live': true,
      });
      onEvent?.({
        type: 'TEXT_MESSAGE_CONTENT',
        runId: '5',
        threadId: 'agt_1',
        messageId: 'shared-live',
        delta: 'A live shared answer',
        'cma:live': true,
      });
    });
    expect(screen.getByText('A live shared answer')).toBeInTheDocument();
    expect(screen.queryByText('A different Agent')).not.toBeInTheDocument();
    expect(document.querySelector('.active-thinking')).toBeInTheDocument();
    expect(screen.getAllByText('The repository is ready.')).toHaveLength(1);
  });
}
