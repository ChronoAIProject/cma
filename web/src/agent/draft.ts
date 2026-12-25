import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type Dispatch,
  type SetStateAction,
} from 'react';
import type { CmaWebClient } from '../api/client';
import type { DraftAttachment } from './attachments';
import {
  draftReadError,
  draftWriteError,
  emptyDraft,
  importEmptyAgentDraft,
  readAgentDraft,
  removeAgentDraft,
  saveAgentDraft,
  subscribeDrafts,
  type DraftValue,
} from './draftStorage';
import { requireDraftIdentity, retainAgentDraftOwner } from './draftIdentity';

/** What the message box holds. */
export type DraftMessage = Pick<DraftValue, 'content' | 'attachments'>;

export interface AgentDraft {
  readonly importText?: (
    source: { readonly owner: string; readonly agentId: string; readonly text: string },
    current: () => boolean,
  ) => { readonly verify: () => boolean } | undefined;
  readonly content: string;
  readonly setContent: Dispatch<SetStateAction<string>>;
  readonly attachments: readonly DraftAttachment[];
  readonly setAttachments: Dispatch<SetStateAction<readonly DraftAttachment[]>>;
  /**
   * Changes text and files in one step. React can save the first of two steps at once and the second
   * one only when it draws, and a page that is left in between keeps half of the message.
   */
  readonly setMessage: (change: (message: DraftMessage) => DraftMessage) => void;
  readonly error?: string;
  readonly recoveryBlocked?: boolean;
  readonly retryStorage?: () => void;
  readonly discardSaved?: () => void;
}
interface Entry {
  readonly value: DraftValue;
  readonly error?: string;
  readonly unread?: boolean;
}
function restore(owner: string, agentId?: string): Entry {
  if (!owner || !agentId) return { value: emptyDraft };
  try {
    requireDraftIdentity();
    return { value: readAgentDraft(owner, agentId) };
  } catch {
    return { value: emptyDraft, error: draftReadError, unread: true };
  }
}
function persist(owner: string, agentId: string | undefined, value: DraftValue): Entry {
  if (!owner || !agentId) return { value };
  try {
    requireDraftIdentity();
    saveAgentDraft(owner, agentId, value);
    return { value };
  } catch {
    return { value, error: draftWriteError };
  }
}

/** The setters for one of the two alone. */
function useFields(setMessage: AgentDraft['setMessage']) {
  const setContent = useCallback<Dispatch<SetStateAction<string>>>(
    (change) =>
      setMessage((message) => ({
        ...message,
        content: typeof change === 'function' ? change(message.content) : change,
      })),
    [setMessage],
  );
  const setAttachments = useCallback<Dispatch<SetStateAction<readonly DraftAttachment[]>>>(
    (change) =>
      setMessage((message) => ({
        ...message,
        attachments: typeof change === 'function' ? change(message.attachments) : change,
      })),
    [setMessage],
  );
  return { setContent, setAttachments };
}

/** For a message box whose page keeps no draft. */
export function useUnsavedDraft(): AgentDraft {
  const [message, setMessage] = useState<DraftMessage>({ content: '', attachments: [] });
  return { ...message, setMessage, ...useFields(setMessage) };
}

/** Browser identity is stable across clients; callbacks still belong to one visit. */
export function useAgentDraft(
  client: CmaWebClient,
  viewerId: string,
  agentId: string | undefined,
): AgentDraft {
  const [stored, setStored] = useState(() => {
    retainAgentDraftOwner(viewerId);
    return {
      scope: { client, viewerId, agentId },
      entry: restore(viewerId, agentId),
      cache: new Map<string, Entry>(),
    };
  });
  const { scope } = stored;
  const active = useRef<typeof stored | undefined>(undefined);
  const editing = useRef(false);
  useLayoutEffect(() => {
    active.current = stored;
    editing.current = false;
    return () => {
      active.current = undefined;
    };
  }, [stored]);
  const current =
    scope.client === client && scope.viewerId === viewerId && scope.agentId === agentId;
  if (!current) {
    const sameOwner = scope.viewerId === viewerId;
    if (!sameOwner) retainAgentDraftOwner(viewerId);
    const cache = sameOwner ? new Map(stored.cache) : new Map<string, Entry>();
    if (sameOwner && scope.agentId) cache.set(scope.agentId, stored.entry);
    const entry = (agentId ? cache.get(agentId) : undefined) ?? restore(viewerId, agentId);
    cache.delete(agentId ?? '');
    setStored({ scope: { client, viewerId, agentId }, entry, cache });
  }
  // One subscription per mount: switching Agents must not leave a gap that loses an acceptance.
  useEffect(
    () =>
      subscribeDrafts((owner, removal) => {
        setStored((previous) => {
          const { scope } = previous;
          if (owner !== scope.viewerId) return previous;
          if (removal.kind === 'owner')
            return {
              ...previous,
              scope: { ...scope },
              entry: { value: emptyDraft },
              cache: new Map(),
            };
          if (removal.kind === 'deleted-agent') {
            if (scope.agentId === removal.agentId) {
              if (previous.entry.value === emptyDraft && !previous.entry.error) return previous;
              return { ...previous, scope: { ...scope }, entry: { value: emptyDraft } };
            }
            if (!previous.cache.has(removal.agentId)) return previous;
            const cache = new Map(previous.cache);
            cache.delete(removal.agentId);
            return { ...previous, cache };
          }
          const { agentId: acceptedAgent, revision, error } = removal;
          const cache = new Map(previous.cache);
          if (cache.get(acceptedAgent)?.value.revision === revision) cache.delete(acceptedAgent);
          return {
            ...previous,
            cache,
            entry:
              acceptedAgent === scope.agentId && previous.entry.value.revision === revision
                ? { value: emptyDraft, error }
                : previous.entry,
          };
        });
      }),
    [],
  );
  const update = useCallback(
    (change: (value: DraftValue) => DraftValue) => {
      if (active.current?.scope !== scope) return;
      editing.current = true;
      const revision = crypto.randomUUID();
      setStored((previous) => {
        if (previous.scope !== scope) return previous;
        const value = { ...change(previous.entry.value), revision, commandKey: undefined };
        // A damaged record is preserved until the owner explicitly discards or recovers it.
        const entry = previous.entry.unread
          ? { ...previous.entry, value }
          : persist(scope.viewerId, scope.agentId, value);
        return { ...previous, entry };
      });
    },
    [scope],
  );
  const setMessage = useCallback<AgentDraft['setMessage']>(
    (change) => update((value) => ({ ...value, ...change(value) })),
    [update],
  );
  const fields = useFields(setMessage);
  const retryStorage = () =>
    setStored((previous) => {
      if (previous.scope !== scope) return previous;
      if (previous.entry.unread) {
        const recovered = restore(viewerId, agentId);
        if (previous.entry.value.revision !== '')
          return {
            ...previous,
            entry: {
              ...previous.entry,
              error:
                recovered.error ??
                'Copy your current text, then discard the saved draft to save this version. The saved draft has been left intact.',
            },
          };
        return { ...previous, entry: recovered };
      }
      return { ...previous, entry: persist(viewerId, agentId, previous.entry.value) };
    });
  const discardSaved = () =>
    setStored((previous) => {
      if (previous.scope !== scope || !agentId) return previous;
      try {
        requireDraftIdentity();
        removeAgentDraft(viewerId, agentId);
        return { ...previous, entry: persist(viewerId, agentId, previous.entry.value) };
      } catch {
        return { ...previous, entry: { ...previous.entry, error: draftWriteError } };
      }
    });
  const entry = current ? stored.entry : { value: emptyDraft };
  return {
    importText: ({ owner, agentId: targetAgent, text }, permitted) => {
      const entry = active.current?.scope === scope ? active.current.entry : undefined;
      const canImport = () =>
        active.current?.scope === scope &&
        !editing.current &&
        owner === scope.viewerId &&
        targetAgent === scope.agentId &&
        active.current.entry === entry &&
        entry !== undefined &&
        !entry.error &&
        !entry.unread &&
        !entry.value.content &&
        entry.value.attachments.length === 0 &&
        entry.value.commandKey === undefined &&
        permitted();
      if (!scope.agentId || !canImport()) return;
      try {
        requireDraftIdentity();
        const imported = importEmptyAgentDraft(scope.viewerId, scope.agentId, text, canImport);
        if (!imported) return;
        const next = { ...active.current!, entry: { value: imported } };
        active.current = next;
        setStored(next);
        return {
          verify: () => {
            if (active.current?.scope !== scope || editing.current || !permitted()) return false;
            const saved = readAgentDraft(scope.viewerId, scope.agentId!);
            return (
              active.current.entry.value.revision === imported.revision &&
              saved.revision === imported.revision &&
              saved.content === text &&
              saved.attachments.length === 0 &&
              saved.commandKey === undefined
            );
          },
        };
      } catch {
        return undefined;
      }
    },
    ...entry.value,
    error: entry.error,
    recoveryBlocked: entry.unread,
    ...fields,
    setMessage,
    retryStorage,
    discardSaved,
  };
}
