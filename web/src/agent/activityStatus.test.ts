import { expect, it } from 'vitest';
import { AGENT_DETAIL } from '../test/agent';
import { navigationFixture, workspaceFixture } from '../test/hierarchy';
import { conversationFromTranscript, foldAgentEvent } from './conversation';
import { projectActivity } from './activityStatus';
import type { ReadyAgent } from './loadAgent';
import { observedTaskStatus } from '../shell/taskStatus';

const at = '2026-11-01T00:00:00Z';
function running(): ReadyAgent {
  return {
    detail: AGENT_DETAIL,
    workspace: workspaceFixture(),
    conversation: foldAgentEvent(
      conversationFromTranscript({ agentId: AGENT_DETAIL.id, turns: [], throughSeq: 0 }),
      {
        seq: 1,
        appendedAt: at,
        kind: { type: 'turn_started', turn_sequence: 1 },
      },
    ),
  };
}

it('waits for evidence when older history is incomplete and no live head was verified', () => {
  const state = running();
  expect(projectActivity({ ...state, historyLoading: true }).status).toBe('loading');
  expect(projectActivity({ ...state, historyUnavailable: true }).status).toBe('unknown');
  expect(projectActivity(state).status).toBe('working');
});

it.each([
  ['turn_completed', 'completed'],
  ['turn_failed', 'failed'],
  ['turn_interrupted', 'interrupted'],
] as const)(
  'displays %s from recorded activity and leaves the resource status alone',
  (type, expected) => {
    const state = running();
    const conversation = foldAgentEvent(state.conversation, {
      seq: 2,
      appendedAt: at,
      kind: { type, turn_sequence: 1, failure: { class: 'runtime', detail: 'Synthetic failure' } },
    });
    expect(projectActivity({ ...state, conversation }).status).toBe(expected);
    expect(state.detail.status).toBe('ready');
    const newer = foldAgentEvent(conversation, {
      seq: 3,
      appendedAt: at,
      kind: { type: 'turn_started', turn_sequence: 3 },
    });
    const late = foldAgentEvent(newer, {
      seq: 4,
      appendedAt: at,
      kind: { type, turn_sequence: 1 },
    });
    expect(projectActivity({ ...state, conversation: late }).status).toBe('working');
  },
);

it('does not override equally recent or newer resource evidence, lifecycle barriers or another Agent', () => {
  const state = running();
  const summary = state.workspace.agents[0]!;
  expect(projectActivity(state, { ...summary, updatedAt: at }).status).toBeUndefined();
  expect(
    projectActivity(state, { ...summary, status: 'stopped', updatedAt: at }).status,
  ).toBeUndefined();
  expect(projectActivity(state, { ...summary, id: 'other-agent', updatedAt: at }).status).toBe(
    'working',
  );
  expect(
    projectActivity({
      ...state,
      detail: { ...state.detail, status: 'stopped' },
      historyLoading: true,
    }).status,
  ).toBeUndefined();
  const task = { agent: state.detail, status: 'loading' as const };
  const sandbox = navigationFixture()[0]!.sandbox;
  expect(observedTaskStatus(summary, sandbox, task)).toBe('loading');
  expect(observedTaskStatus(summary, { ...sandbox, status: 'paused' }, task)).toBe('paused');
  expect(observedTaskStatus({ ...summary, status: 'ready', taskStatus: 'stopped' }, sandbox)).toBe(
    'interrupted',
  );
  expect(observedTaskStatus({ ...summary, status: 'stopped' }, sandbox, task)).toBe('stopped');
  expect(
    observedTaskStatus({ ...summary, id: 'other-agent', taskStatus: 'completed' }, sandbox, task),
  ).toBe('completed');
});
