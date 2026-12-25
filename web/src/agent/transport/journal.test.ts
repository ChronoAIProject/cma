import { beforeEach, expect, it, vi } from 'vitest';
import { pendingApproval } from './controls.fixture';
import { agentTransportJournal, clearAgentTransport } from './journal';

beforeEach(() => sessionStorage.clear());

it('recovers a lost POST reply after reload with the original action and key', () => {
  const first = agentTransportJournal(sessionStorage, 'alice', 'agent-one');
  expect(first.select(true)).toBe('responses_v2');
  const sent = first.retainControl(pendingApproval('original'));
  const restarted = agentTransportJournal(sessionStorage, 'alice', 'agent-one');
  expect(restarted.select(false)).toBe('responses_v2');
  expect(restarted.retainControl(pendingApproval('another'))).toEqual(sent);
  expect(() => restarted.retainControl(pendingApproval('another', 'other approval'))).toThrow(
    'Recover your pending action',
  );
  restarted.acceptedControl(sent.key, 'cmd_retained');
  expect(first.readControl()).toEqual({ ...sent, commandId: 'cmd_retained' });
  expect(restarted.retainControl(pendingApproval('next', 'other approval')).key).toBe('next');
});

it('keeps old tabs on AG-UI across flag reversal and separates Agent selection', () => {
  const old = agentTransportJournal(sessionStorage, 'alice', 'old-agent');
  expect(old.select(false)).toBe('agui');
  expect(agentTransportJournal(sessionStorage, 'alice', 'old-agent').select(true)).toBe('agui');
  const newer = agentTransportJournal(sessionStorage, 'alice', 'new-agent');
  expect(newer.select(true)).toBe('responses_v2');
  expect(() => old.retainControl(pendingApproval('mixed'))).toThrow('has not selected');
});

it('retains a receipt and refuses conflicting late receipts', () => {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agent-one');
  journal.select(true);
  const { key } = journal.retainControl(pendingApproval('original'));
  expect(() => journal.acceptedControl('wrong-key', 'cmd_retained')).toThrow('retained request');
  journal.acceptedControl(key, 'cmd_retained');
  journal.acceptedControl(key, 'cmd_retained');
  expect(() => journal.acceptedControl(key, 'another')).toThrow('retained request');
  expect(() => journal.refusedControl(key)).toThrow('pending action');
  expect(journal.readControl()?.commandId).toBe('cmd_retained');
});

it('prevents stale callbacks after logout or another account signs in', () => {
  sessionStorage.setItem('unrelated-draft', 'keep');
  const alice = agentTransportJournal(sessionStorage, 'alice', 'same-agent');
  alice.select(true);
  const pending = alice.retainControl(pendingApproval('private'));
  clearAgentTransport(sessionStorage);
  const bob = agentTransportJournal(sessionStorage, 'bob', 'same-agent');
  expect(bob.readControl()).toBeNull();
  expect(bob.select(false)).toBe('agui');
  expect(() => alice.acceptedControl(pending.key, 'cmd_retained')).toThrow('sign-in changed');
  expect(() => alice.requireCurrent()).toThrow('sign-in changed');
  expect(sessionStorage.getItem('unrelated-draft')).toBe('keep');
  const aliceAgain = agentTransportJournal(sessionStorage, 'alice', 'same-agent');
  expect(aliceAgain.readControl()).toBeNull();
  expect(() => bob.select(true)).toThrow('sign-in changed');
});

it('cannot create a fresh request when retained bytes are corrupt or storage refuses a write', () => {
  const storage = {
    getItem: (key: string) => sessionStorage.getItem(key),
    setItem: vi.fn((key: string, value: string) => sessionStorage.setItem(key, value)),
    removeItem: (key: string) => sessionStorage.removeItem(key),
    key: (index: number) => sessionStorage.key(index),
    get length() {
      return sessionStorage.length;
    },
  };
  const journal = agentTransportJournal(storage, 'alice', 'agent-one');
  journal.select(true);
  storage.setItem.mockImplementationOnce(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  expect(() => journal.retainControl(pendingApproval('never sent'))).toThrow('Full');
  expect(journal.readControl()).toBeNull();
  const pending = journal.retainControl(pendingApproval('retained before sending'));
  storage.setItem.mockImplementationOnce(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  expect(() => journal.acceptedControl(pending.key, 'cmd_retained')).toThrow('Full');
  expect(journal.readControl()).toEqual(pending);
  const key = [...Array.from({ length: storage.length }, (_, index) => storage.key(index))].find(
    (key) => key?.endsWith(':alice:agent-one'),
  )!;
  sessionStorage.setItem(key, '{broken');
  expect(() => journal.retainControl(pendingApproval('replacement'))).toThrow(
    'could not be recovered',
  );
  expect(() => journal.select(false)).toThrow('could not be recovered');
});

it('permits replacing a request only after its exact admission refusal', () => {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agent-one');
  journal.select(true);
  const pending = journal.retainControl(pendingApproval('first'));
  expect(() => journal.refusedControl('foreign')).toThrow('pending action');
  expect(journal.readControl()).toEqual(pending);
  journal.refusedControl(pending.key);
  expect(journal.readControl()).toBeNull();
  expect(journal.retainControl(pendingApproval('corrected')).key).toBe('corrected');
});
