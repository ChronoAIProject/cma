import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AccessConversation, AccessNotifications } from './AgentAccessRequests';
import { MessageStream } from './MessageStream';
import type { AgentAccessRequest } from './accessRequests';
import { conversationFromTranscript } from './conversation';
import type { ObservedAccessNotification } from './externalEventMessage';
import type { ConversationMessage, ConversationState } from './model';

const approvalId = `aar_${'a'.repeat(64)}`;
const otherId = `aar_${'b'.repeat(64)}`;
const notice = 'Access ready. Your Agent was notified.';
const beforeApproval = conversationFromTranscript({ agentId: 'agent', throughSeq: 10, turns: [] });

function approval(conversation: ConversationState, status: AgentAccessRequest['status']) {
  return (
    <AccessConversation
      value={{
        request: {
          id: approvalId,
          agent_id: 'agent',
          status,
          services: ['api-github'],
          reason: 'Synthetic request.',
        },
        scope: 'owner',
        submittingApproval: false,
        controls: null,
      }}
    >
      <AccessNotifications value={receipts}>
        <MessageStream conversation={conversation} onApproval={vi.fn()} />
      </AccessNotifications>
    </AccessConversation>
  );
}

const receipts = new Map<string, ObservedAccessNotification>([
  [approvalId, { afterSequence: 8, proposedServices: ['api-github'], label: 'GitHub' }],
  [otherId, { afterSequence: 9, proposedServices: ['lean4human'], label: 'Lean4Human' }],
]);

function receipt(requestId: string, service: string): ConversationMessage {
  return {
    id: 'event:11',
    sequence: 11,
    runId: '4',
    role: 'user',
    content: `The owner approved service access request ${requestId}. The updated agent key has been delivered to this Sandbox with access to: ${service}. Continue the original task in this conversation and retry the service operation that needed access. Do not print or reveal credentials.`,
    status: 'complete',
  };
}

function answer(sequence: number): ConversationMessage {
  return {
    id: `event:${sequence}`,
    sequence,
    runId: '4',
    role: 'assistant',
    content: 'Sample answer.',
    status: 'complete',
  };
}

it.each([
  {
    name: 'an older page filling an empty transcript',
    messages: [answer(5)],
    latestTurnId: '4',
    cursor: 10,
  },
  {
    name: 'a late historical answer in the current turn',
    messages: [answer(9)],
    latestTurnId: '4',
    cursor: 10,
  },
  {
    name: 'a verified receipt for a different request',
    messages: [receipt(otherId, 'lean4human')],
    latestTurnId: '4',
    cursor: 11,
    receiptLabel: 'Access active · Lean4Human',
  },
  {
    name: 'an unverified receipt',
    messages: [receipt(approvalId, 'lean4human')],
    latestTurnId: '4',
    cursor: 11,
    receiptLabel: 'Service access update',
  },
])(
  'keeps approval confirmation after $name',
  ({ name, messages, latestTurnId, cursor, receiptLabel }) => {
    const initial =
      name === 'an older page filling an empty transcript'
        ? beforeApproval
        : { ...beforeApproval, latestTurnId, messages: [answer(7)] };
    const view = render(approval(initial, 'pending'));
    view.rerender(approval(initial, 'succeeded'));
    expect(screen.getByText(notice)).toBeVisible();
    view.rerender(
      approval(
        { ...initial, messages: [...initial.messages, ...messages], latestTurnId, cursor },
        'succeeded',
      ),
    );
    if (receiptLabel) expect(screen.getByText(receiptLabel)).toBeVisible();
    expect(screen.getByText(notice)).toBeVisible();
  },
);

it('expires after new live output in an already visible message', () => {
  const liveAnswer: ConversationMessage = {
    id: 'live-answer',
    runId: '4',
    role: 'assistant',
    content: 'Checking the sample.',
    status: 'streaming',
    liveOnly: true,
    liveProgress: { received: 2, afterSequence: 10 },
  };
  const initial = {
    ...beforeApproval,
    latestTurnId: '4',
    messages: [liveAnswer],
    lastLiveProgress: 2,
  };
  const view = render(approval(initial, 'pending'));
  view.rerender(approval(initial, 'succeeded'));
  expect(screen.getByText(notice)).toBeVisible();

  const updated = {
    ...liveAnswer,
    content: 'Checking the sample. The review is ready.',
    liveProgress: { received: 3, afterSequence: 10 },
  };
  view.rerender(approval({ ...initial, messages: [updated], lastLiveProgress: 3 }, 'succeeded'));
  expect(screen.queryByText(notice)).toBeNull();
});
