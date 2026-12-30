import { useContext, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { AgentLifecycleCreateInput } from '../api/client';
import { useIdentityUncertain } from '../auth/identity';
import { discardTaskPrefill, taskPrefillText, TaskPrefillReady } from '../routing/taskPrefill';
import { hasPendingLifecycleIntent } from './lifecycleIntentStorage';
import {
  compileTaskTemplate,
  editableTaskTemplate,
  emptyTemplate,
  type TaskTemplate,
  type TaskTemplateId,
} from './taskTemplateModel';
import {
  draftReadError,
  emptyTaskDraft,
  hasTaskDraftContent,
  keepTaskTemplate,
  matchesTaskDraft,
  openTaskDraftStore,
  remainingTaskDraft,
  revisionForLegacyDraft,
  taskDraftStorageKey,
  type TaskDraft,
} from './taskDraftStorage';
export { taskDraftStorageKey, legacyTaskDraftStorageKey } from './taskDraftStorage';

const saveError =
  'Your task could not be saved. Copy your text and restore browser session storage before starting a task.';
const draftUpdated = new Set<
  (key: string, body: AgentLifecycleCreateInput, revision: string | undefined) => void
>();
const mountedDrafts = new Map<string, number>();
export function taskDraftIsMounted(key: string) {
  return (mountedDrafts.get(key) ?? 0) > 0;
}

export function useTaskHomePrefill(owner: string | undefined, eligible: boolean) {
  const ready = useContext(TaskPrefillReady);
  const identityUncertain = useIdentityUncertain();
  const text = ready && eligible && !identityUncertain ? taskPrefillText(owner) : undefined;
  useLayoutEffect(() => {
    if (ready) discardTaskPrefill();
  }, [ready]);
  return text !== undefined && !hasPendingLifecycleIntent({ owner }) ? text : undefined;
}

function readTaskDraft(owner?: string, workspaceId?: string, sandboxId?: string) {
  const store = openTaskDraftStore(owner, workspaceId, sandboxId);
  try {
    return { store, ...store.read() };
  } catch {
    return { store, draft: emptyTaskDraft, recoverable: [], error: draftReadError };
  }
}

function seedTaskDraft(saved: ReturnType<typeof readTaskDraft>, prefill: string | undefined) {
  if (
    prefill !== undefined &&
    saved.draft === emptyTaskDraft &&
    !saved.error &&
    !saved.store.needsSave &&
    saved.recoverable.length === 0
  ) {
    return { ...saved.draft, text: prefill };
  }
}

function updateSubmittedTaskDraft(
  owner: string,
  body: AgentLifecycleCreateInput,
  revision: string | undefined,
  update: (draft: TaskDraft) => TaskDraft,
) {
  if (body.initial_message === undefined) return;
  const store = openTaskDraftStore(owner, body.workspace_id, body.sandbox_id);
  const saved = store.read();
  if (saved.error) throw new Error(saved.error);
  if (saved.draft.revision !== revision || !matchesTaskDraft(saved.draft, body)) return;
  store.save(update(saved.draft));
  for (const notify of draftUpdated) notify(store.key, body, revision);
}

function reviseTaskDraft(draft: TaskDraft): TaskDraft {
  return { ...draft, revision: crypto.randomUUID() };
}

export function renewSubmittedTaskDraft(
  owner: string,
  body: AgentLifecycleCreateInput,
  revision: string | undefined,
) {
  updateSubmittedTaskDraft(owner, body, revision, reviseTaskDraft);
}

export function discardSubmittedTaskDraft(
  owner: string,
  body: AgentLifecycleCreateInput,
  revision?: string,
  reason: 'completed' | 'discarded' = 'completed',
) {
  if (reason === 'completed' && revision === undefined) return;
  try {
    updateSubmittedTaskDraft(owner, body, revision, (draft) => {
      const remaining = remainingTaskDraft(draft);
      if (remaining === emptyTaskDraft) return remaining;
      const revised = reviseTaskDraft(remaining);
      return reason === 'discarded'
        ? { ...revised, repositoryUrl: '', repositoryRef: '', machineIncluded: false }
        : revised;
    });
  } catch (error) {
    if (reason === 'discarded') throw error;
    // Draft cleanup must never block access to the successfully created Agent.
  }
}

export function useTaskDraft(
  owner?: string,
  workspaceId?: string,
  sandboxId?: string,
  allowV2 = false,
  initialText?: string,
  automaticTitle = false,
) {
  const key = taskDraftStorageKey(owner, workspaceId, sandboxId);
  const prefill =
    owner && workspaceId === undefined && sandboxId === undefined ? initialText : undefined;
  useLayoutEffect(() => {
    mountedDrafts.set(key, (mountedDrafts.get(key) ?? 0) + 1);
    return () => {
      const count = (mountedDrafts.get(key) ?? 1) - 1;
      if (count) mountedDrafts.set(key, count);
      else mountedDrafts.delete(key);
    };
  }, [key]);
  const [initial] = useState(() => readTaskDraft(owner, workspaceId, sandboxId));
  const [draft, setDraft] = useState(() => seedTaskDraft(initial, prefill) ?? initial.draft);
  const current = useRef(draft);
  const legacyRevision = useRef<string>(undefined);
  if (prefill !== undefined && draft === emptyTaskDraft && !initial.error) {
    const seeded = seedTaskDraft(readTaskDraft(owner), prefill);
    if (seeded) setDraft(seeded);
  }
  useLayoutEffect(() => {
    current.current = draft;
  }, [draft]);
  const [error, setError] = useState(initial.error);
  const [recoverable, setRecoverable] = useState(initial.recoverable);
  useEffect(() => {
    if (initial.error) return;
    const draft = current.current;
    const save = (value: TaskDraft) => {
      try {
        const saved = initial.store.save(value);
        current.current = saved.draft;
        setDraft(saved.draft);
        setRecoverable(saved.recoverable);
        setError(undefined);
      } catch {
        setError(saveError);
      }
    };
    if (initial.store.needsSave) save(draft);
    if (draft !== initial.draft || draft.revision || !hasTaskDraftContent(draft)) return;
    let active = true;
    void revisionForLegacyDraft(initial.store.key, draft).then(
      (revision) => {
        if (!active || current.current !== draft) return;
        legacyRevision.current = revision;
        save({ ...draft, revision });
      },
      () => {
        if (active && current.current === draft) setError(saveError);
      },
    );
    return () => {
      active = false;
    };
  }, [initial]);
  useEffect(() => {
    const notify = (
      discardedKey: string,
      body: AgentLifecycleCreateInput,
      revision: string | undefined,
    ) => {
      if (
        discardedKey !== key ||
        current.current.revision !== revision ||
        !matchesTaskDraft(current.current, body)
      )
        return;
      const saved = initial.store.read();
      current.current = saved.draft;
      setDraft(saved.draft);
      setRecoverable(saved.recoverable);
      setError(saved.error);
    };
    draftUpdated.add(notify);
    return () => {
      draftUpdated.delete(notify);
    };
  }, [initial, key]);
  const persist = (value: TaskDraft) => {
    if (initial.error) {
      setError(initial.error);
      return undefined;
    }
    try {
      const saved = initial.store.save(value);
      current.current = saved.draft;
      setDraft(saved.draft);
      setRecoverable(saved.recoverable);
      setError(undefined);
      return value.revision;
    } catch (reason) {
      setError(
        reason instanceof Error && reason.message.startsWith('Another saved draft')
          ? reason.message
          : saveError,
      );
      return undefined;
    }
  };
  const change = (value: TaskDraft) => {
    const edited = revise(value);
    current.current = edited;
    setDraft(edited);
    persist(edited);
  };
  const revise = (value: TaskDraft) =>
    reviseTaskDraft({ ...value, titleMode: automaticTitle ? 'automatic' : undefined });
  const switchDraft = (value: TaskDraft) => Boolean(persist(revise(value)));
  return {
    ...draft,
    upgradingRevision:
      draft === initial.draft && !draft.revision && hasTaskDraftContent(draft) && !error,
    recoverable,
    restoreSavedDraft: (id: string) => {
      if (initial.error) return false;
      try {
        const saved = initial.store.restore(id, current.current);
        current.current = saved.draft;
        setDraft(saved.draft);
        setRecoverable(saved.recoverable);
        setError(undefined);
        return true;
      } catch (reason) {
        setError(
          reason instanceof Error && reason.message.startsWith('Another saved draft')
            ? reason.message
            : saveError,
        );
        return false;
      }
    },
    selectTemplate: (id: TaskTemplateId) => {
      const draft = current.current;
      const retained = draft.template ? keepTaskTemplate(draft, draft.template) : draft;
      const selected =
        draft.template?.id === id
          ? draft.template
          : retained.templates?.find((template) => template.id === id);
      return switchDraft(
        keepTaskTemplate(retained, selected ?? emptyTemplate(id, allowV2 ? 2 : 1)),
      );
    },
    changeTemplate: (template: TaskTemplate) => change(keepTaskTemplate(current.current, template)),
    clearTemplate: () => {
      const template = current.current.template;
      const compiled = template ? compileTaskTemplate(editableTaskTemplate(template)) : undefined;
      return switchDraft({
        ...(template ? keepTaskTemplate(current.current, template) : current.current),
        template: undefined,
        text: compiled && !compiled.issue ? compiled.text : current.current.text,
      });
    },
    changeMachineIncluded: (enabled: boolean) => {
      change({ ...current.current, machineIncluded: enabled });
    },
    changeRepository: (url: string, reference: string) => {
      change({ ...current.current, repositoryUrl: url, repositoryRef: reference });
    },
    error,
    persist: (template = current.current.template) => {
      const currentDraft = current.current;
      const submittedDraft = template ? keepTaskTemplate(currentDraft, template) : currentDraft;
      if (submittedDraft.revision) return persist(submittedDraft);
      if (currentDraft === initial.draft && hasTaskDraftContent(currentDraft)) {
        return legacyRevision.current
          ? persist({ ...submittedDraft, revision: legacyRevision.current })
          : undefined;
      }
      return persist(reviseTaskDraft(submittedDraft));
    },
    change: (text: string) => {
      change({ ...current.current, text });
    },
  };
}
