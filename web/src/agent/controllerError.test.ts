import { ApiError } from '@cma/client';
import { describe, expect, it } from 'vitest';
import type { AgentDetail } from '../api/types';
import { refusedAfterLookup } from '../vocabulary/commandAnswer';
import { AGENT_DETAIL } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import { conversationFromTranscript } from './conversation';
import { errorMessage, messageError, stoppedMessage } from './controllerError';
import type { ConversationState } from './model';

it.each([
  [422, 'invalid_response_input', /^The Agent can’t take this message\./],
  [409, 'agent_command_not_admissible', /^The Agent didn’t take this message\./],
  [409, 'agent_not_ready', /^The Agent can’t take messages right now\./],
  [409, 'agent_command_admission_conflict', /while your message was on its way\.$/],
  [422, 'agent_command_key_conflict', /^CMA may already have received this message\./],
  [404, 'response_not_found', /^You can’t reach this Agent right now\./],
])('says what %i %s means for a message, and only for a message', (status, code, words) => {
  const error = new ApiError(status, 'From the server', code);
  expect(messageError(error)).toMatch(words);
  // Stop, approvals and the live updates get the same codes.
  expect(errorMessage(error)).not.toMatch(words);
});

it.each([401, 403, 500])('says the same about a message for %i', (status) => {
  const error = new ApiError(status, 'From the server');
  expect(messageError(error)).toBe(errorMessage(error));
});

describe('a code that certainly refuses a command', () => {
  const ofMessages = [
    [409, 'agent_command_not_admissible'],
    [409, 'agent_not_ready'],
    [409, 'response_control_not_admitted'],
    [409, 'response_interrupt_not_admitted'],
    [503, 'admission_paused'],
    [503, 'sandbox_capacity_unavailable'],
    [503, 'session_capacity_unavailable'],
  ] as const;
  /** The list of waiting messages says itself that such a message has changed or left it. */
  const ofWaitingMessages = [
    'queued_input_not_admitted',
    'queued_response_cancellation_not_admitted',
  ];
  /** No message gets these. The pages of the other commands explain them. */
  const ofOtherCommands = [
    'agent_limit_reached',
    'bot_conflict',
    'sandbox_limit_reached',
    'sandbox_not_ready',
    'share_recipient_unavailable',
    'trigger_draft_changed',
    'trigger_not_published',
    'trigger_retired',
    'unsafe_interactive_share',
    'workspace_limit_reached',
    'workspace_name_conflict',
  ];

  it('belongs to messages or to other commands', () => {
    const known = [...ofMessages.map(([, code]) => code), ...ofWaitingMessages, ...ofOtherCommands];
    expect(known.sort()).toEqual([...refusedAfterLookup].sort());
  });

  it.each(ofMessages)('has a sentence of its own: %i %s', (status, code) => {
    const words = (of: string) => messageError(new ApiError(status, 'From the server', of));
    expect(words(code)).not.toBe('From the server');
    expect(words(code)).not.toBe(words('a_code_that_nobody_knows'));
  });
});

describe('an Agent that has stopped', () => {
  const empty = conversationFromTranscript({ agentId: 'agt_1', turns: [], throughSeq: 0 });
  /** What the conversation says after the last reading of the details. */
  const stopped = {
    ...empty,
    agentStatus: 'stopped' as const,
    agentStatusAt: '2099-01-01T00:00:00Z',
  };
  const says = (detail: Partial<AgentDetail>, conversation: ConversationState = stopped) =>
    stoppedMessage({
      status: 'ready',
      detail: { ...AGENT_DETAIL, ...detail },
      workspace: workspaceFixture(),
      conversation,
    });

  it('says whether it can be restarted only if its details were read after the stop', () => {
    expect(says({})).toBe('This Agent has stopped.');
    expect(says({ status: 'stopped' })).toMatch(
      /^This Agent has stopped and cannot be restarted\./,
    );
    expect(says({ status: 'stopped', restartAvailable: true })).toBe(
      'This Agent has stopped. Use Restart Agent to continue.',
    );
    expect(says({}, empty)).toBeUndefined();
  });
});
