import { useStore } from 'zustand';
import { createStore } from 'zustand/vanilla';

export interface ToastScope {
  readonly viewerId: string | null;
  readonly authEpoch: number;
  readonly resource: string;
  readonly stateRevision: string;
}

export interface ToastInput {
  readonly id: string;
  readonly scope: ToastScope;
  readonly tone: 'success' | 'info' | 'warning' | 'error';
  readonly message: string;
  readonly action?: { readonly label: string; readonly run: () => void };
}

export interface ToastEntry extends ToastInput {
  readonly revision: number;
  readonly trigger?: WeakRef<HTMLElement>;
}

interface ToastState {
  readonly scopes: ReadonlyMap<string, ToastScope>;
  readonly entries: readonly ToastEntry[];
  readonly dismissed: ReadonlyMap<string, ToastEntry>;
  readonly revision: number;
  readonly politeRevision: number;
  readonly assertiveRevision: number;
}

const store = createStore<ToastState>()(() => ({
  scopes: new Map(),
  entries: [],
  dismissed: new Map(),
  revision: 0,
  politeRevision: 0,
  assertiveRevision: 0,
}));

const scopeKey = (scope: ToastScope) =>
  JSON.stringify([scope.viewerId, scope.authEpoch, scope.resource]);
const sameScope = (a: ToastScope, b: ToastScope) =>
  scopeKey(a) === scopeKey(b) && a.stateRevision === b.stateRevision;
type ToastScopeMatch = Partial<Pick<ToastScope, 'viewerId' | 'authEpoch' | 'resource'>> & {
  readonly resourcePrefix?: string;
};
const matches = (scope: ToastScope, match: ToastScopeMatch) =>
  (match.viewerId === undefined || scope.viewerId === match.viewerId) &&
  (match.authEpoch === undefined || scope.authEpoch === match.authEpoch) &&
  (match.resource === undefined || scope.resource === match.resource) &&
  (match.resourcePrefix === undefined || scope.resource.startsWith(match.resourcePrefix));

export function setToastScope(scope: ToastScope): void {
  const state = store.getState();
  const previous = state.scopes.get(scopeKey(scope));
  if (previous && sameScope(previous, scope)) return;
  const scopes = new Map(state.scopes);
  scopes.set(scopeKey(scope), scope);
  const current = (item: ToastEntry) =>
    scopeKey(item.scope) !== scopeKey(scope) || sameScope(item.scope, scope);
  store.setState({
    scopes,
    entries: state.entries.filter(current),
    dismissed: new Map([...state.dismissed].filter(([, item]) => current(item))),
  });
}

export function publishToast(input: ToastInput): boolean {
  const state = store.getState();
  const registered = state.scopes.get(scopeKey(input.scope));
  if (!registered || !sameScope(registered, input.scope)) return false;
  const previous = state.entries.find((entry) => entry.id === input.id);
  const dismissed = state.dismissed.get(input.id);
  if (
    dismissed &&
    sameScope(dismissed.scope, input.scope) &&
    dismissed.message === input.message &&
    dismissed.tone === input.tone
  ) {
    if (previous) store.setState({ entries: state.entries.filter((item) => item !== previous) });
    return true;
  }
  const unchanged =
    previous &&
    sameScope(previous.scope, input.scope) &&
    previous.message === input.message &&
    previous.tone === input.tone;
  const trigger =
    previous?.trigger ??
    (document.activeElement instanceof HTMLElement && document.activeElement !== document.body
      ? new WeakRef(document.activeElement)
      : undefined);
  const entry = { ...input, revision: unchanged ? previous.revision : state.revision + 1, trigger };
  store.setState({
    revision: entry.revision === previous?.revision ? state.revision : entry.revision,
    ...(!unchanged
      ? input.tone === 'error'
        ? { assertiveRevision: entry.revision }
        : { politeRevision: entry.revision }
      : {}),
    entries: previous
      ? state.entries.map((item) => (item === previous ? entry : item))
      : [...state.entries, entry],
  });
  return true;
}

export function invalidateToasts(match: ToastScopeMatch): void {
  const state = store.getState();
  store.setState({
    scopes: new Map([...state.scopes].filter(([, scope]) => !matches(scope, match))),
    entries: state.entries.filter(({ scope }) => !matches(scope, match)),
    dismissed: new Map([...state.dismissed].filter(([, entry]) => !matches(entry.scope, match))),
  });
}

export function dismissToast(id: string, revision: number): void {
  const state = store.getState();
  const entry = state.entries.find((item) => item.id === id && item.revision === revision);
  if (!entry) return;
  store.setState({
    entries: state.entries.filter((item) => item !== entry),
    dismissed: new Map(state.dismissed).set(id, entry),
  });
}

export function runToastAction(id: string, revision: number): void {
  const entry = store
    .getState()
    .entries.find((item) => item.id === id && item.revision === revision);
  if (entry) entry.action?.run();
}

export function useToastEntries() {
  return useStore(store, (state) => state.entries);
}

export function subscribeToastDismissal(listener: (entry: ToastEntry) => void) {
  return store.subscribe((state, previous) => {
    for (const [id, entry] of state.dismissed)
      if (previous.dismissed.get(id) !== entry) listener(entry);
  });
}

export function useToastAnnouncementRevisions() {
  return {
    polite: useStore(store, (state) => state.politeRevision),
    assertive: useStore(store, (state) => state.assertiveRevision),
  };
}

/** Capture a visible result before reading so an older reply cannot withdraw a newer operation. */
export function currentSuccessToast(viewerId: string, authEpoch: number, resource: string) {
  return store
    .getState()
    .entries.find(
      (entry) =>
        entry.tone === 'success' && matches(entry.scope, { viewerId, authEpoch, resource }),
    );
}

export function invalidateToastResult(entry: ToastEntry) {
  const current = store.getState().entries.find((item) => item.id === entry.id);
  if (current?.revision === entry.revision) invalidateToasts(entry.scope);
}
