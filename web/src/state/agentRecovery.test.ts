import { afterEach, expect, it, vi } from 'vitest';
import {
  accessDecisionStorageKey,
  feedbackAuthority,
  loadAccessDecision,
  pendingFeedback,
  reasonDraft,
  retainFeedback,
  retainReasonDraft,
  saveAccessDecision,
} from './agentRecovery';
import { controlRecovery } from './browserControlRecovery';
import { loadScopeUpdate, saveScopeUpdate } from './scopeUpdateStorage';
import {
  agentDraftKey,
  requireDraftIdentity,
  retainAgentDraftOwner,
  saveAgentDraft,
} from './agentDrafts';

afterEach(() => {
  vi.restoreAllMocks();
  retainAgentDraftOwner();
  feedbackAuthority(undefined, false);
  sessionStorage.clear();
});

it('reloads only an access decision in the matching account, Agent and request', () => {
  const intent = { key: 'decision-one', action: 'deny', services: [] } as const;
  saveAccessDecision('viewer', 'agent-one', 'request-one', intent);
  expect(loadAccessDecision('viewer', 'agent-one', 'request-one').intent).toEqual(intent);
  expect(loadAccessDecision('other', 'agent-one', 'request-one')).toEqual({});
  expect(loadAccessDecision('viewer', 'agent-two', 'request-one')).toEqual({});
  expect(loadAccessDecision('viewer', 'agent-one', 'request-two')).toEqual({});
  sessionStorage.setItem(
    accessDecisionStorageKey('viewer', 'agent-one', 'request-one'),
    JSON.stringify({ version: 1, intent: { ...intent, key: 42 } }),
  );
  expect(loadAccessDecision('viewer', 'agent-one', 'request-one')).toEqual({
    error: expect.stringContaining('could not be read'),
  });
});

it('rejects malformed scope update intent while preserving the retained record', () => {
  const intent = { key: 'update-one', expectedServices: ['storage'], services: ['github'] };
  saveScopeUpdate('viewer', 'agent-one', intent);
  expect(loadScopeUpdate('viewer', 'agent-one').intent).toEqual(intent);
  expect(loadScopeUpdate('other', 'agent-one')).toEqual({});
  const key = sessionStorage.key(0)!;
  const malformed = JSON.stringify({ version: 1, intent: { ...intent, key: 42 } });
  sessionStorage.setItem(key, malformed);
  expect(loadScopeUpdate('viewer', 'agent-one')).toEqual({
    error: expect.stringContaining('could not be read'),
  });
  expect(sessionStorage.getItem(key)).toBe(malformed);
});

it('keeps browser control replay scoped and removes only the settled intent', () => {
  const request = {
    client_id: 'browser-one',
    client_key: '00000000-0000-4000-8000-000000000001',
    context_id: 'context-one',
    operation_id: 'operation-one',
    runtime_incarnation: 'incarnation-one',
  };
  const open = () => controlRecovery('viewer', 'agent-one', 'incarnation-one', 'context-one');
  open().save(request);
  expect(open().read()).toEqual(request);
  expect(
    controlRecovery('other', 'agent-one', 'incarnation-one', 'context-one').read(),
  ).toBeUndefined();
  expect(
    controlRecovery('viewer', 'agent-one', 'incarnation-two', 'context-one').read(),
  ).toBeUndefined();
  expect(
    controlRecovery('viewer', 'agent-one', 'incarnation-one', 'context-two').read(),
  ).toBeUndefined();
  open().clear('different-operation');
  expect(open().read()).toEqual(request);
  open().clear(request.operation_id);
  expect(open().read()).toBeUndefined();
});

it('keeps drafts closed after failed identity cleanup until cleanup can finish', () => {
  retainAgentDraftOwner('viewer');
  saveAgentDraft('viewer', 'agent-one', { revision: 'one', content: 'Draft', attachments: [] });
  const remove = vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
    throw new DOMException('Fixture denial', 'SecurityError');
  });
  retainAgentDraftOwner('other');
  expect(requireDraftIdentity).toThrow('could not be isolated');
  expect(sessionStorage.getItem(agentDraftKey('viewer', 'agent-one'))).not.toBeNull();
  remove.mockRestore();

  retainAgentDraftOwner('other');
  expect(requireDraftIdentity).not.toThrow();
  expect(sessionStorage.getItem(agentDraftKey('viewer', 'agent-one'))).toBeNull();
});

it('restores an uncertain vote only for its viewer and clears confirmed intent', () => {
  retainFeedback('agent-one', 'viewer', 'event:5', 'down');
  expect(pendingFeedback('agent-one', 'viewer')).toEqual({ 'event:5': 'down' });
  expect(pendingFeedback('agent-one', 'other')).toEqual({});
  expect(pendingFeedback('agent-two', 'viewer')).toEqual({});
  retainFeedback('agent-one', 'viewer', 'event:5', undefined);
  expect(pendingFeedback('agent-one', 'viewer')).toEqual({});
});

it('keeps a failed vote write in memory and closes the reason draft on authority changes', () => {
  const write = vi.spyOn(Storage.prototype, 'setItem').mockImplementationOnce(() => {
    throw new DOMException('Fixture quota', 'QuotaExceededError');
  });
  retainFeedback('agent-one', 'viewer', 'event:5', 'up');
  expect(pendingFeedback('agent-one', 'viewer')).toEqual({ 'event:5': 'up' });
  write.mockRestore();
  retainFeedback('agent-one', 'viewer', 'event:5', undefined);
  expect(pendingFeedback('agent-one', 'viewer')).toEqual({});

  const draft = { reasons: [], comment: 'Unsent feedback' };
  feedbackAuthority('viewer', true);
  retainReasonDraft('agent-one', 'viewer', 'event:5', draft);
  expect(reasonDraft('agent-one', 'viewer', 'event:5')).toEqual(draft);
  feedbackAuthority('other', true);
  expect(reasonDraft('agent-one', 'viewer', 'event:5')).toBeUndefined();
});
