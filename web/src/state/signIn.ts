// This file can go when the server names the sign-in: `GET /auth/session` has no value that is new
// for each one.
import {
  isSignOutNotice,
  openSignOutChannel,
  readSignOutNotice,
  SIGN_OUT_NOTICE_KEY,
} from './authRecovery';
import { browserStorage, tabStorage } from './persisted';

const MARKER_KEY = 'cma.auth.sign-in';
/** Set in a tab that was sent to the sign-in. It survives the cleanup of the tab. */
const STARTED_KEY = 'cma.auth.sign-in-started';

/** Replaces the saved marker while the browser refuses storage. It ends with the page. */
let unsaved: string | undefined;
/** This page has sent its own tab to the sign-in. What it still hears is about the old one. */
let leaving = false;

/**
 * Tells two sign-ins of this browser apart. The server keeps the keys of sent messages per
 * sign-in and does not say which one is current. The value is random, so it says nothing about
 * the person, and it also changes when the same person signs in again. All tabs share it, and a
 * sign-out in any of them changes it, also in a tab that runs an older version.
 *
 * It changes twice: when a sign-in starts, and when it returns with an account. Between the two,
 * other tabs still work under the old sign-in. It can change once too often, but a sign-in in
 * another browser stays unnoticed.
 */
export function currentSignIn(): string {
  return `${marker()}/${readSignOutNotice() ?? ''}`;
}

function marker(): string {
  if (unsaved) return unsaved;
  try {
    const saved = browserStorage().getItem(MARKER_KEY);
    if (saved) return saved;
  } catch {
    // The new one is kept in memory.
  }
  return replaceMarker();
}

function replaceMarker(): string {
  const next = crypto.randomUUID();
  try {
    browserStorage().setItem(MARKER_KEY, next);
    unsaved = undefined;
  } catch {
    unsaved = next;
  }
  return next;
}

/** Another sign-in starts or has taken over, in a window that cannot say so itself. */
export function changeSignIn(): void {
  replaceMarker();
  // The browser tells the other tabs what it has saved.
  if (unsaved === undefined) return;
  const channel = openSignOutChannel();
  channel?.postMessage({ signIn: unsaved });
  channel?.close();
}

/** A sign-in starts in this tab, or in a window that this page has opened for it. */
export function beginSignIn(tab: Window = window): void {
  changeSignIn();
  expectSignIn(tab);
}

/** The tab goes to a page that can lead to a sign-in. */
export function expectSignIn(tab: Window): void {
  if (tab === window) leaving = true;
  try {
    tab.sessionStorage.setItem(STARTED_KEY, '1');
  } catch {
    // Only the start of this sign-in is noticed then.
  }
}

/** CMA has named the account of this browser. */
export function confirmSignIn(): void {
  if (returnedFromSignIn()) changeSignIn();
  else marker();
}

/** CMA has answered that nobody is signed in. Every further such answer changes nothing. */
export function endSignIn(): void {
  returnedFromSignIn();
  unsaved = undefined;
  try {
    browserStorage().removeItem(MARKER_KEY);
  } catch {
    // The next marker is a new one, because this page has forgotten the old one.
  }
}

/**
 * Whether this page is where a sign-in of this tab has led to. It says so once. A page that was
 * opened with Back is not: the person left the sign-in, and Forward can still finish it.
 */
function returnedFromSignIn(): boolean {
  if (leaving) return false;
  try {
    if (tabStorage().getItem(STARTED_KEY) === null) return false;
    const [page] = performance.getEntriesByType('navigation') as PerformanceNavigationTiming[];
    if (page?.type === 'back_forward') return false;
    tabStorage().removeItem(STARTED_KEY);
    return true;
  } catch {
    return false;
  }
}

const listeners = new Set<() => void>();
let stopListening: (() => void) | undefined;

/**
 * Calls the listener when another tab has changed the sign-in, and returns how to stop it. One
 * change can call it more than once. While the browser refuses storage, the marker of this page
 * follows the other tabs only as long as somebody listens.
 */
export function onSignInChange(listener: () => void): () => void {
  const entry = () => listener();
  listeners.add(entry);
  stopListening ??= listen();
  return () => {
    listeners.delete(entry);
    if (listeners.size > 0) return;
    stopListening?.();
    stopListening = undefined;
  };
}

function listen(): () => void {
  const report = () => {
    for (const listener of [...listeners]) listener();
  };
  const saved = ({ key }: StorageEvent) => {
    // The key is null when the whole storage was cleared.
    if (key === MARKER_KEY || key === null) unsaved = undefined;
    else if (key !== SIGN_OUT_NOTICE_KEY) return;
    report();
  };
  const told = ({ data }: MessageEvent<unknown>) => {
    if (isSignOutNotice(data)) unsaved = undefined;
    else {
      const next = markerFrom(data);
      // This page also hears itself.
      if (next === undefined || next === unsaved) return;
      unsaved = next;
    }
    report();
  };
  const channel = openSignOutChannel();
  channel?.addEventListener('message', told);
  window.addEventListener('storage', saved);
  return () => {
    channel?.close();
    window.removeEventListener('storage', saved);
  };
}

function markerFrom(data: unknown): string | undefined {
  if (typeof data !== 'object' || data === null || !('signIn' in data)) return undefined;
  return isSignOutNotice(data.signIn) ? data.signIn : undefined;
}
