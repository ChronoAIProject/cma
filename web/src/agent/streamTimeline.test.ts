import { expect, it, vi } from 'vitest';
import { conversationFromTranscript, foldLiveEvent } from './conversation';
import type { ConversationState } from './model';
import { createStreamTimeline } from './streamTimeline';

function history(): ConversationState {
  return {
    ...conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] }),
    messages: [
      {
        id: 'first',
        role: 'assistant',
        runId: 'old',
        content: 'History',
        status: 'complete',
        order: 1,
      },
      { id: 'reply', role: 'assistant', runId: 'live', content: '', status: 'streaming', order: 4 },
    ],
    toolCalls: [
      { id: 'one', title: 'One', status: 'completed', order: 2 },
      { id: 'two', title: 'Two', status: 'completed', order: 3 },
    ],
  };
}

it('does not sort or rebuild historical tool groups when only text changes', () => {
  const { project } = createStreamTimeline();
  const state = history();
  const baseline = project(state);
  const next = foldLiveEvent(
    state,
    {
      type: 'TEXT_MESSAGE_CONTENT',
      threadId: 'agent',
      runId: 'live',
      messageId: 'reply',
      delta: 'More',
    },
    'agent',
  );
  const sort = vi.spyOn(Array.prototype, 'sort');
  let projected: ReturnType<typeof project>;
  try {
    projected = project(next);
    expect(sort).not.toHaveBeenCalled();
  } finally {
    sort.mockRestore();
  }
  expect(projected.items[0]).toBe(baseline.items[0]);
  expect(projected.items[1]).toBe(baseline.items[1]);
  expect(projected.items[2]).toMatchObject({ kind: 'message', item: { content: 'More' } });
  expect(projected.continued).toBe(baseline.continued);
  expect(projected.finalReply).toBe(baseline.finalReply);
  expect(project(next)).toBe(projected);
  const thinking = foldLiveEvent(
    next,
    {
      type: 'REASONING_MESSAGE_CONTENT',
      threadId: 'agent',
      runId: 'live',
      messageId: 'thinking',
      delta: 'Inspecting',
    },
    'agent',
  );
  expect(project(thinking)).toBe(projected);
  expect(project(state).items).toEqual(baseline.items);
});

it('updates grouped failures and rebuilds ordering when a settled tool moves', () => {
  const { project } = createStreamTimeline();
  const baseline = history();
  const original = project(baseline);
  const changed = {
    ...baseline,
    toolCalls: baseline.toolCalls.map((tool) => ({ ...tool, status: 'failed', detail: 'Failure' })),
  };
  expect(project(changed).items[1]).toMatchObject({
    kind: 'tools',
    failed: true,
    items: [{ detail: 'Failure' }, { detail: 'Failure' }],
  });
  expect(original.items[1]).toMatchObject({ failed: false });
  const moved = {
    ...changed,
    toolCalls: [changed.toolCalls[0]!, { ...changed.toolCalls[1]!, order: 5 }],
  };
  expect(project(moved).items.map((item) => item.kind)).toEqual([
    'message',
    'tool',
    'message',
    'tool',
  ]);
});

it('refreshes author continuation and final-reply placement after history and identity changes', () => {
  const { project } = createStreamTimeline();
  const baseline = history();
  expect(project(baseline).continued.has('reply')).toBe(true);
  const changed = {
    ...baseline,
    messages: baseline.messages.map((message) =>
      message.id === 'reply' ? { ...message, role: 'user' as const } : message,
    ),
  };
  expect(project(changed).continued.has('reply')).toBe(false);
  const recovered = {
    ...baseline,
    messages: [
      {
        id: 'recovered',
        role: 'assistant' as const,
        runId: 'live',
        content: 'Earlier',
        status: 'complete' as const,
        order: 0,
      },
      ...baseline.messages,
    ],
  };
  expect(project(recovered).items[0]).toMatchObject({ item: { id: 'recovered' } });
  expect(project(recovered).finalReply.get('live')).toBe('reply');
  const ephemeral = {
    ...recovered,
    messages: recovered.messages.map((message) =>
      message.id === 'reply' ? { ...message, liveOnly: true } : message,
    ),
  };
  expect(project(ephemeral).finalReply.get('live')).toBe('recovered');
});

it('updates pending-tool visibility, empty plans and recovery notices', () => {
  const { project } = createStreamTimeline();
  const state = {
    ...history(),
    activeRunId: 'live',
    toolCalls: [{ id: 'pending', runId: 'live', title: 'Work', status: 'running', order: 2 }],
    plans: [{ id: 'plan', entries: [], order: 3 }],
  };
  expect(project(state).items).toHaveLength(2);
  const stopped = {
    ...state,
    activeRunId: undefined,
    plans: [{ ...state.plans[0]!, entries: [{ title: 'Finish', status: 'pending' }] }],
    recovery: [{ id: 'notice', title: 'Recovered', detail: 'Loaded history', order: 5 }],
  };
  expect(project(stopped).items.map((item) => item.kind)).toEqual([
    'message',
    'tool',
    'plan',
    'message',
    'recovery',
  ]);
});

it.each([false, true])(
  'projects recorded tools at turn end (command inspected: %s)',
  (inspected) => {
    const { project, keepLiveCommand } = createStreamTimeline();
    const state: ConversationState = {
      ...history(),
      activeRunId: 'live',
      toolCalls: [
        {
          id: 'command',
          title: 'Run',
          kind: 'execute',
          runId: 'live',
          status: 'running',
          order: 2,
        },
        { id: 'read', title: 'Read', kind: 'read', runId: 'live', status: 'completed', order: 3 },
      ],
    };
    expect(project(state, true).items[1]).toMatchObject({ kind: 'command' });
    if (inspected) keepLiveCommand('command');
    const settled = {
      ...state,
      toolCalls: state.toolCalls.map((tool) => ({ ...tool, status: 'completed' })),
    };
    expect(project(settled, true).items[1]).toMatchObject({ kind: 'command' });
    const ended = project({ ...settled, activeRunId: undefined }, true);
    expect(ended.items[1]).toMatchObject(
      inspected
        ? { kind: 'command', item: { id: 'command', status: 'completed' } }
        : { kind: 'tools', items: [{ id: 'command' }, { id: 'read' }] },
    );
  },
);

it('places the accepted command before its first turn entry, then replaces it with the recorded input', () => {
  const { project } = createStreamTimeline();
  const state: ConversationState = {
    ...history(),
    activeRunId: '5',
    responseBinding: { commandId: 'cmd_new', responseId: 'resp_new', turnSequence: 5 },
    toolCalls: [{ id: 'work', runId: '5', title: 'Read notes', status: 'completed', order: 2 }],
    messages: [
      history().messages[0]!,
      {
        id: 'live',
        role: 'assistant',
        runId: '5',
        content: 'Draft reply',
        status: 'streaming',
        liveOnly: true,
        order: 3,
      },
    ],
    plans: [{ id: 'plan', runId: '5', order: 4, entries: [{ title: 'Read', status: 'pending' }] }],
    approvals: [{ id: 'approval', runId: '5', reason: 'Read', order: 5 }],
  };
  const accepted = {
    id: 'local',
    text: 'Read the notes',
    status: 'Sent',
    sending: false,
    commandId: 'cmd_new',
  };
  expect(project(state, false, [accepted]).items.map(({ kind }) => kind)).toEqual([
    'message',
    'sent',
    'tool',
    'message',
    'plan',
    'approval',
  ]);

  const recorded = {
    ...state,
    messages: [
      ...state.messages,
      {
        id: 'event:6',
        role: 'user' as const,
        runId: '5',
        status: 'complete' as const,
        content: accepted.text,
        commandId: 'cmd_new',
        responseId: 'resp_new',
        order: 6,
      },
    ],
  };
  const projected = project(recorded, false, []).items;
  expect(projected.map(({ kind }) => kind)).toEqual([
    'message',
    'message',
    'tool',
    'message',
    'plan',
    'approval',
  ]);
  expect(projected[1]).toMatchObject({ item: { id: 'event:6' } });
});

it('keeps an earlier opener ahead of a later turn even when the earlier history has no rows', () => {
  const { project } = createStreamTimeline();
  const early = { commandId: 'cmd_1', responseId: 'resp_1', turnSequence: 1 };
  const late = { commandId: 'cmd_3', responseId: 'resp_3', turnSequence: 3 };
  const openers = [late, early].map(({ turnSequence, ...receipt }) => ({
    id: `local:${turnSequence}`,
    text: `Question ${turnSequence}`,
    status: 'Sent',
    sending: false,
    ...receipt,
  }));
  const state: ConversationState = {
    ...history(),
    toolCalls: [],
    messages: [
      {
        id: 'next-reply',
        role: 'assistant',
        runId: '3',
        status: 'complete',
        content: 'Second reply',
        order: 1,
      },
    ],
    pendingResponseBindings: new Map([
      [early.commandId, early],
      [late.commandId, late],
    ]),
  };
  const rowIds = (projection: ReturnType<typeof project>) =>
    projection.items.map((row) => (row.kind === 'tools' ? row.id : row.item.id));
  expect(rowIds(project(state, false, openers))).toEqual(['local:1', 'local:3', 'next-reply']);

  const recorded: ConversationState = {
    ...state,
    messages: [
      ...state.messages,
      ...openers.map((opener, index) => ({
        commandId: opener.commandId,
        responseId: opener.responseId,
        id: `event:${index + 4}`,
        runId: index === 0 ? '3' : '1',
        role: 'user' as const,
        status: 'complete' as const,
        content: opener.text,
        order: index + 2,
      })),
    ],
  };
  expect(rowIds(project(recorded))).toEqual(['event:5', 'event:4', 'next-reply']);
});

it('does not sort a thousand rows while a reply runs whose question is not recorded yet', () => {
  const { project } = createStreamTimeline();
  const reply = {
    id: 'reply',
    role: 'assistant' as const,
    runId: '5',
    status: 'streaming' as const,
    order: 1000,
  };
  const earlier = Array.from({ length: 1000 }, (_, order) => ({
    id: `history:${order}`,
    role: 'assistant' as const,
    status: 'complete' as const,
    content: 'Recorded answer',
    order,
  }));
  const conversation = history();
  const running = (content: string): ConversationState => ({
    ...conversation,
    activeRunId: '5',
    responseBinding: { commandId: 'cmd_5', responseId: 'resp_5', turnSequence: 5 },
    toolCalls: [],
    messages: [...earlier, { ...reply, content }],
  });
  const question = (status: string) => [
    { id: 'local', text: 'Question', status, sending: false, commandId: 'cmd_5' },
  ];
  const baseline = project(running('First'), false, question(''));
  const sort = vi.spyOn(Array.prototype, 'sort');
  let projected = baseline;
  try {
    // Each step is a new object of the same message, as the page gives it.
    for (let piece = 0; piece < 10; piece += 1)
      projected = project(running(`Piece ${piece}`), false, question(piece === 9 ? 'Sent' : ''));
    expect(sort).not.toHaveBeenCalled();
  } finally {
    sort.mockRestore();
  }
  expect(projected.items[0]).toBe(baseline.items[0]);
  expect(projected.items[1000]).toMatchObject({ kind: 'sent', item: { status: 'Sent' } });
  expect(projected.items[1001]).toMatchObject({ item: { content: 'Piece 9' } });
});
