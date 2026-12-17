import { beforeEach, expect, it } from 'vitest';
import { clearSignedOutTab, retainVerifiedTabOwner } from '../auth/tabRecovery';
import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import {
  firstTaskFailureDismissed,
  rememberFirstTaskFailureDismissal,
} from './firstTaskFailureDismissal';

beforeEach(() => {
  clearSignedOutTab();
  localStorage.clear();
});

it('remembers each dismissed attempt for its owner and Agent', () => {
  rememberFirstTaskFailureDismissal('owner-a', 'agent', 'attempt-1');
  expect(firstTaskFailureDismissed('owner-a', 'agent', 'attempt-1')).toBe(true);
  expect(firstTaskFailureDismissed('owner-b', 'agent', 'attempt-1')).toBe(false);
  expect(firstTaskFailureDismissed('owner-a', 'another-agent', 'attempt-1')).toBe(false);
  expect(firstTaskFailureDismissed('owner-a', 'agent', 'attempt-2')).toBe(false);

  rememberFirstTaskFailureDismissal('owner-a', 'agent', 'attempt-2');
  expect(firstTaskFailureDismissed('owner-a', 'agent', 'attempt-1')).toBe(true);
  expect(firstTaskFailureDismissed('owner-a', 'agent', 'attempt-2')).toBe(true);
});

it('restores the first account’s dismissal after cross-tab sign-out and an account change', () => {
  retainVerifiedTabOwner('owner-a');
  rememberFirstTaskFailureDismissal('owner-a', 'agent', 'attempt');

  localStorage.setItem(SIGN_OUT_NOTICE_KEY, crypto.randomUUID());
  retainVerifiedTabOwner('owner-b');
  expect(firstTaskFailureDismissed('owner-b', 'agent', 'attempt')).toBe(false);

  clearSignedOutTab();
  retainVerifiedTabOwner('owner-a');
  expect(firstTaskFailureDismissed('owner-a', 'agent', 'attempt')).toBe(true);
});

it('recognizes existing records only for the saved account and attempt', () => {
  localStorage.setItem(
    'cma:first-task-failure:' + JSON.stringify(['owner-a', 'agent']),
    JSON.stringify(['previous-generation', 'attempt-1']),
  );
  expect(firstTaskFailureDismissed('owner-a', 'agent', 'attempt-1')).toBe(true);
  expect(firstTaskFailureDismissed('owner-a', 'agent', 'attempt-2')).toBe(false);
  expect(firstTaskFailureDismissed('owner-b', 'agent', 'attempt-1')).toBe(false);
});

it('bounds stored dismissal markers and keeps the newly dismissed attempt', () => {
  localStorage.setItem('unrelated-preference', 'value');
  for (let attempt = 0; attempt < 129; attempt++) {
    rememberFirstTaskFailureDismissal('owner', 'agent', String(attempt));
  }

  expect(localStorage).toHaveLength(129);
  expect(localStorage.getItem('unrelated-preference')).toBe('value');
  expect(firstTaskFailureDismissed('owner', 'agent', '128')).toBe(true);
});
