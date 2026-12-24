import {
  clearHistoryHandoff,
  isRetainableHistoryState,
  readHistoryHandoff,
  saveHistoryHandoff,
} from '../state/historyHandoff';
import { tabRecoveryScope } from '../state/recoveryScope';
import { browserHistoryIndex, documentEntry, fields, replaceDocumentEntry } from './history';
import { retainTaskPrefill, taskPrefillLanding } from './taskPrefill';

const handoffParameter = 'cmaHistoryDocument';

function matchingHandoff(url: URL, id: string) {
  const snapshot = readHistoryHandoff(id);
  if (!snapshot) return;
  let expected: URL;
  try {
    expected = new URL(snapshot.destination);
  } catch {
    return;
  }
  if (expected.searchParams.has(handoffParameter)) return;
  expected.searchParams.set(handoffParameter, id);
  if (url.href === expected.href) return snapshot;
}

/** Run before mounting: legacy entries must unload this document, not emit an unknowable popstate. */
export function prepareHistoryDocument(
  replace = (destination: string) => window.location.replace(destination),
): boolean {
  const initial = new URL(window.location.href);
  const entry = fields(documentEntry());
  const landing =
    import.meta.env.VITE_TASK_HOME_PREFILL_ENABLED === 'true'
      ? taskPrefillLanding(initial, handoffParameter)
      : undefined;
  const url = landing?.clean ?? initial;
  let prefill = landing?.prefill;
  if (landing) {
    try {
      replaceDocumentEntry(documentEntry(), url.href);
    } catch {
      prefill = undefined;
    }
  }
  const initialPrefill = landing?.transient ? undefined : prefill;
  const handoff = url.searchParams.get(handoffParameter);
  const indexed =
    browserHistoryIndex() !== undefined ||
    typeof entry.__TSR_index === 'number' ||
    fields(entry.cmaNavigation).documentBoundary === true;
  if (!tabRecoveryScope()) {
    // Without a verifiable scope, establish a new document boundary without
    // restoring any saved history. A native history index needs no replacement.
    if (handoff) {
      url.searchParams.delete(handoffParameter);
      const state = indexed
        ? documentEntry()
        : { cmaNavigation: { session: crypto.randomUUID(), index: 0, documentBoundary: true } };
      replaceDocumentEntry(state, url.href);
      return true;
    }
    if (indexed) {
      if (initialPrefill) retainTaskPrefill(initialPrefill);
      return true;
    }
    url.searchParams.set(handoffParameter, crypto.randomUUID());
    replace(url.href);
    return false;
  }
  if (handoff) {
    const snapshot = matchingHandoff(url, handoff);
    if (snapshot) {
      replaceDocumentEntry(
        {
          ...snapshot.state,
          cmaNavigation: { session: crypto.randomUUID(), index: 0, documentBoundary: true },
        },
        snapshot.destination,
      );
      clearHistoryHandoff(handoff);
      if (landing?.transient && prefill) retainTaskPrefill(prefill);
      return true;
    }
    if (!isRetainableHistoryState(documentEntry()))
      throw new Error('History state cannot be retained.');
    console.warn('CMA ignored an unavailable or invalid history handoff.');
    url.searchParams.delete(handoffParameter);
    if (indexed) replaceDocumentEntry(documentEntry(), url.href);
  }
  if (indexed) {
    if (initialPrefill) retainTaskPrefill(initialPrefill);
    return true;
  }

  // A distinct URL creates a new Document; replacing/reloading the identical URL does not.
  // Carry only existing history state across that replacement, never an editor draft.
  const current = documentEntry();
  if (!isRetainableHistoryState(current)) throw new Error('History state cannot be retained.');
  // Replay has always spread the prior state onto the navigation record.
  const state = current === null ? null : { ...current };
  // A successful replay removes its own key. Other entries may be retained for diagnosis.
  const id = crypto.randomUUID();
  saveHistoryHandoff(id, { state, destination: url.href });
  url.searchParams.set(handoffParameter, id);
  if (initialPrefill)
    url.search = new URL(initialPrefill.returnTo, url).search + '&' + url.search.slice(1);
  replace(url.href);
  return false;
}
