import type { AuthState } from '../auth/types';
import { createContext, useLayoutEffect } from 'react';
import { router } from './router';

export const TASK_PREFILL_PATH = '/agent-manager';
const parameter = 'prefill';
const queryPrefix = parameter + '=';
const prefix = TASK_PREFILL_PATH + '?' + queryPrefix;
const maxEncodedBytes = 2048;
const maxScalars = 512;
const encodedValue = /^(?:[A-Za-z0-9._*+-]|%[A-Fa-f0-9]{2})+$/u;
const disallowedText = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\\]/u;

interface TaskPrefill {
  readonly text: string;
  readonly returnTo: string;
}

export function parseTaskPrefill(relative: string): TaskPrefill | undefined {
  if (!relative.startsWith(prefix) || relative.length > prefix.length + maxEncodedBytes) return;
  const encoded = relative.slice(prefix.length);
  if (!encodedValue.test(encoded)) return;
  let text: string;
  try {
    text = decodeURIComponent(encoded.replaceAll('+', ' '));
  } catch {
    return;
  }
  if (!text.trim() || disallowedText.test(text) || Array.from(text).length > maxScalars) return;
  const query = new URLSearchParams([[parameter, text]]).toString().replaceAll('+', '%20');
  if (query.length > queryPrefix.length + maxEncodedBytes) return;
  return { text, returnTo: TASK_PREFILL_PATH + '?' + query };
}

export function taskPrefillLanding(url: URL, historyParameter: string) {
  if (url.pathname !== TASK_PREFILL_PATH || !url.searchParams.has(parameter)) return;
  const relative = url.href.slice(url.origin.length);
  const clean = new URL(url);
  clean.searchParams.delete(parameter);
  const handoff = relative.indexOf('&' + historyParameter + '=');
  const transient =
    handoff !== -1 &&
    !relative.includes('#') &&
    !relative.slice(handoff + 1).includes('&') &&
    clean.searchParams.size === 1 &&
    clean.searchParams.has(historyParameter);
  return {
    clean,
    prefill: parseTaskPrefill(transient ? relative.slice(0, handoff) : relative),
    transient,
  };
}

type Visit =
  | { readonly kind: 'initial' | 'anonymous'; readonly prefill: TaskPrefill }
  | { readonly kind: 'owner'; readonly id: string; readonly prefill: TaskPrefill };

let visit: Visit | undefined;
let stopWatching: (() => void) | undefined;
export const TaskPrefillReady = createContext(true);

export function taskPrefillPending() {
  return visit !== undefined;
}

export function discardTaskPrefill() {
  visit = undefined;
  stopWatching?.();
  stopWatching = undefined;
}

export function retainTaskPrefill(prefill: TaskPrefill) {
  discardTaskPrefill();
  visit = { kind: 'initial', prefill };
  const stop = router.onArrival(discardTaskPrefill);
  window.addEventListener('pagehide', discardTaskPrefill, true);
  stopWatching = () => {
    stop();
    window.removeEventListener('pagehide', discardTaskPrefill, true);
  };
}

function atTaskHome() {
  return window.location.href === window.location.origin + TASK_PREFILL_PATH;
}

export function observeTaskPrefillIdentity(state: AuthState, explicitlySignedOut: boolean) {
  if (!visit) return;
  if (explicitlySignedOut || state.status === 'error' || !atTaskHome()) {
    discardTaskPrefill();
  } else if (state.status === 'anonymous' && visit.kind === 'initial') {
    visit = { kind: 'anonymous', prefill: visit.prefill };
  } else if (state.status === 'authenticated' && visit.kind === 'initial' && !state.user.visitor) {
    visit = { kind: 'owner', id: state.user.id, prefill: visit.prefill };
  } else if (
    (visit.kind === 'owner' &&
      (state.status !== 'authenticated' || state.user.id !== visit.id || state.user.visitor)) ||
    (state.status === 'authenticated' && visit.kind === 'anonymous') ||
    (state.status === 'authenticated' && state.user.visitor)
  ) {
    discardTaskPrefill();
  }
}

export function taskPrefillSignInTarget() {
  if (visit && visit.kind !== 'owner' && atTaskHome()) return visit.prefill.returnTo;
}

export function taskPrefillText(owner: string | undefined) {
  if (
    owner &&
    visit &&
    (visit.kind === 'initial' || (visit.kind === 'owner' && visit.id === owner)) &&
    atTaskHome() &&
    document.visibilityState === 'visible'
  )
    return visit.prefill.text;
}

export function PrefillConsentReceipt({
  scope,
  onReady,
}: {
  readonly scope: string;
  readonly onReady: (scope: string) => void;
}) {
  useLayoutEffect(() => onReady(scope), [onReady, scope]);
  return null;
}
