import {
  createContext,
  useCallback,
  useContext,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import {
  AgentFileError,
  fileBase64,
  type AgentFileContent,
  type AgentFilesClient,
} from '../../api/agentFiles';
import { invalidateToasts, publishToast, setToastScope } from '../../state/toasts';
import { useConcurrentCommands } from '../command';
import { resourceScopeId, useResourceAuthority } from '../resourceQuery';

export const unconfirmedFileSave =
  "We couldn't confirm the save. Check the file before trying again.";
export const fileSaveConflict = 'The file changed; refresh before saving.';

export interface FileSaveScope {
  readonly client: AgentFilesClient;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly shared: boolean;
  readonly runtimeVersion?: string;
  readonly incarnation?: string;
}

export interface FileSaveInput {
  readonly path: string;
  readonly originalDigest: string;
  readonly text: string;
  readonly policyRevision?: number;
}

type Outcome =
  | { readonly kind: 'saved'; readonly content: AgentFileContent }
  | { readonly kind: 'rejected'; readonly error: AgentFileError }
  | { readonly kind: 'uncertain'; readonly reason?: 'unavailable' };

type ObserverFeedback = 'inline' | 'recovery' | 'background';
export type FileSaveFailure = 'conflict' | 'unavailable';

type SaveRecord = {
  readonly id: string;
  readonly scope: FileSaveScope;
  readonly input: FileSaveInput;
} & (
  | { readonly kind: 'pending'; readonly cancel: () => void }
  | {
      readonly kind: 'settled';
      readonly outcome: Outcome;
      readonly feedback: 'waiting' | 'inline' | 'toast' | 'recovery';
    }
);

const workspaceIdentity = ({ client, viewerId, shared, agentId }: FileSaveScope) =>
  [resourceScopeId(client), viewerId, shared, agentId] as const;
const workspaceKey = (scope: FileSaveScope) => JSON.stringify(workspaceIdentity(scope));
const saveKey = (scope: FileSaveScope, path: string) =>
  JSON.stringify([...workspaceIdentity(scope), path]);

function pendingSave(records: ReadonlyMap<string, SaveRecord>, scope: FileSaveScope) {
  const key = workspaceKey(scope);
  return [...records.values()].find(
    (record) => record.kind === 'pending' && workspaceKey(record.scope) === key,
  );
}

const sameRuntime = (a: FileSaveScope, b: FileSaveScope, checking = false) =>
  (a.runtimeVersion === b.runtimeVersion ||
    (checking && (a.runtimeVersion === undefined || b.runtimeVersion === undefined))) &&
  (!a.incarnation || !b.incarnation || a.incarnation === b.incarnation);

export function isFileSaveDenial(error: AgentFileError) {
  return error.status === 401 || error.status === 403 || error.code === 'resource_not_found';
}

function safeRejection(cause: unknown): AgentFileError | undefined {
  if (!(cause instanceof AgentFileError)) return undefined;
  const { code, status, problem } = cause;
  if (code === 'file_conflict') return new AgentFileError(fileSaveConflict, status, code, problem);
  if (status >= 400 && status < 500 && status !== 408)
    return new AgentFileError('The file could not be saved.', status, code, problem);
  return undefined;
}

export function fileSaveRecoveryReason(outcome: Outcome): FileSaveFailure | undefined {
  if (
    outcome.kind === 'rejected' &&
    outcome.error.status === 409 &&
    !isFileSaveDenial(outcome.error)
  )
    return 'conflict';
  if (outcome.kind === 'uncertain') return outcome.reason;
}

async function writeFile(
  scope: FileSaveScope,
  input: FileSaveInput,
  lifetime: AbortSignal,
): Promise<Outcome> {
  const bytes = new TextEncoder().encode(input.text);
  const encoded = fileBase64(bytes);
  const signal = AbortSignal.any([lifetime, AbortSignal.timeout(30_000)]);
  const receipt = await scope.client.write(
    scope.agentId,
    {
      path: input.path,
      content_base64: encoded,
      expected_sha256: input.originalDigest,
    },
    { signal },
  );
  signal.throwIfAborted();
  if (
    receipt.path !== input.path ||
    receipt.size_bytes !== bytes.length ||
    typeof receipt.sha256 !== 'string' ||
    !/^[0-9a-f]{64}$/.test(receipt.sha256) ||
    receipt.deleted === true
  )
    return { kind: 'uncertain' };
  return {
    kind: 'saved',
    content: {
      path: receipt.path,
      size_bytes: receipt.size_bytes,
      sha256: receipt.sha256,
      content_base64: encoded,
    },
  };
}

interface FileSaves {
  readonly records: ReadonlyMap<string, SaveRecord>;
  readonly read: (scope: FileSaveScope, path: string) => SaveRecord | undefined;
  readonly start: (scope: FileSaveScope, input: FileSaveInput) => boolean;
  readonly clear: (scope: FileSaveScope, path: string, id: string) => void;
  readonly withdraw: (
    scope: FileSaveScope,
    availability: FileSaveAvailability,
    policyRevision?: number,
  ) => void;
  readonly clearAgent: (agentId: string) => void;
  readonly observe: (scope: FileSaveScope, path: string, feedback: ObserverFeedback) => () => void;
  readonly isPending: (scope: FileSaveScope) => boolean;
}

export type FileSaveAvailability =
  'checking' | 'available' | 'read-only' | 'write-withdrawn' | 'withdrawn';

function withdrawsWrite(
  availability: FileSaveAvailability,
  acceptedRevision: number | undefined,
  currentRevision: number | undefined,
) {
  return (
    availability === 'write-withdrawn' ||
    (availability === 'read-only' &&
      acceptedRevision !== undefined &&
      currentRevision !== undefined &&
      currentRevision > acceptedRevision)
  );
}

const FileSaveContext = createContext<FileSaves | undefined>(undefined);
const toastResource = 'files-save';
const emptyRecords: ReadonlyMap<string, SaveRecord> = new Map();

export function FileSaveProvider({
  client,
  children,
}: {
  readonly client?: AgentFilesClient;
  readonly children: ReactNode;
}) {
  const { subject, epoch, enabled } = useResourceAuthority();
  const authority = useMemo(() => ({ client, subject, epoch }), [client, subject, epoch]);
  const startCommand = useConcurrentCommands(undefined, { finishAdmittedOnReadRefresh: true });
  const [state, setState] = useState({ authority, records: emptyRecords });
  const records = state.authority === authority ? state.records : emptyRecords;
  const current = useRef(records);
  const currentAuthority = useRef<typeof authority | undefined>(undefined);
  const observers = useRef(
    new Set<{ scope: FileSaveScope; key: string; feedback: ObserverFeedback }>(),
  );
  const saveRecord = useCallback(
    (key: string, record?: SaveRecord) => {
      const next = new Map(current.current);
      if (record) next.set(key, record);
      else next.delete(key);
      current.current = next;
      setState({ authority, records: next });
    },
    [authority],
  );
  const clear = useCallback(
    (scope: FileSaveScope, path: string, id: string) => {
      const key = saveKey(scope, path);
      const record = current.current.get(key);
      if (record?.id !== id) return;
      if (record.kind === 'pending') record.cancel();
      saveRecord(key);
    },
    [saveRecord],
  );

  useLayoutEffect(() => {
    currentAuthority.current = authority;
    return () => {
      currentAuthority.current = undefined;
      for (const record of current.current.values()) {
        if (record.kind === 'pending') record.cancel();
      }
      current.current = new Map();
      invalidateToasts({ resource: toastResource });
    };
  }, [authority]);

  const read = useCallback(
    (scope: FileSaveScope, path: string) => {
      if (currentAuthority.current !== authority) return undefined;
      const record = current.current.get(saveKey(scope, path));
      return record && sameRuntime(record.scope, scope) ? record : undefined;
    },
    [authority],
  );

  const start = useCallback(
    (scope: FileSaveScope, input: FileSaveInput) => {
      if (!enabled || scope.client !== client || (subject && scope.viewerId !== subject))
        return false;
      const key = saveKey(scope, input.path);
      if (pendingSave(current.current, scope)) return false;
      const id = crypto.randomUUID();
      let cancel = () => {};
      saveRecord(key, { id, scope, input, kind: 'pending', cancel: () => cancel() });
      const command = startCommand((signal) => writeFile(scope, input, signal));
      cancel = command.cancel;
      if (command.signal.aborted) {
        saveRecord(key);
        void command.result.catch(() => undefined);
        return false;
      }
      const finish = (outcome: Outcome) => {
        if (command.signal.aborted || current.current.get(key)?.id !== id) return;
        saveRecord(key, {
          id,
          scope,
          input,
          kind: 'settled',
          outcome,
          feedback: 'waiting',
        });
      };
      void command.result.then(finish, (cause: unknown) => {
        const error = safeRejection(cause);
        if (error) finish({ kind: 'rejected', error });
        else if (cause instanceof AgentFileError && cause.status === 503)
          finish({ kind: 'uncertain', reason: 'unavailable' });
        else finish({ kind: 'uncertain' });
      });
      return true;
    },
    [client, enabled, saveRecord, startCommand, subject],
  );

  const withdraw = useCallback<FileSaves['withdraw']>(
    (scope, availability, policyRevision) => {
      for (const record of current.current.values()) {
        if (record.scope.agentId !== scope.agentId || record.scope.shared !== scope.shared)
          continue;
        if (
          availability === 'withdrawn' ||
          workspaceKey(record.scope) !== workspaceKey(scope) ||
          !sameRuntime(record.scope, scope, availability === 'checking')
        ) {
          clear(record.scope, record.input.path, record.id);
          invalidateToasts({ resource: toastResource });
        } else if (
          record.kind === 'pending' &&
          withdrawsWrite(availability, record.input.policyRevision, policyRevision)
        ) {
          record.cancel();
          const { id, input } = record;
          saveRecord(saveKey(scope, input.path), {
            id,
            scope: record.scope,
            input,
            kind: 'settled',
            outcome: { kind: 'uncertain' },
            feedback: 'waiting',
          });
        }
      }
    },
    [clear, saveRecord],
  );
  const clearAgent = useCallback(
    (agentId: string) => {
      for (const record of current.current.values())
        if (record.scope.agentId === agentId) clear(record.scope, record.input.path, record.id);
    },
    [clear],
  );

  const isPending = useCallback(
    (scope: FileSaveScope) => pendingSave(current.current, scope) !== undefined,
    [],
  );
  const observe = useCallback<FileSaves['observe']>((scope, path, feedback) => {
    const observer = { scope, key: saveKey(scope, path), feedback };
    observers.current.add(observer);
    return () => {
      observers.current.delete(observer);
    };
  }, []);

  useLayoutEffect(() => {
    if (!enabled) return;
    for (const [key, record] of current.current) {
      if (record.kind !== 'settled' || record.feedback !== 'waiting') continue;
      const matching = [...observers.current].filter(
        (observer) => observer.key === key && sameRuntime(observer.scope, record.scope),
      );
      const { outcome } = record;
      const inline = matching.some((observer) => observer.feedback === 'inline');
      const recovery =
        !inline &&
        fileSaveRecoveryReason(outcome) !== undefined &&
        matching.some((observer) => observer.feedback === 'recovery');
      if (!inline && !recovery) {
        const scope = {
          viewerId: subject ?? record.scope.viewerId ?? null,
          authEpoch: epoch,
          resource: toastResource,
          stateRevision: record.id,
        };
        setToastScope(scope);
        publishToast({
          id: toastResource,
          scope,
          tone: outcome.kind === 'saved' ? 'success' : 'error',
          message:
            outcome.kind === 'saved'
              ? 'File saved.'
              : outcome.kind === 'uncertain'
                ? unconfirmedFileSave
                : outcome.error.message,
        });
      }
      if (matching.length === 0 && record.outcome.kind === 'saved') saveRecord(key);
      else
        saveRecord(key, {
          ...record,
          feedback: inline ? 'inline' : recovery ? 'recovery' : 'toast',
        });
    }
  }, [enabled, epoch, records, saveRecord, subject]);

  const value = useMemo(
    () => ({ records, read, start, clear, withdraw, clearAgent, observe, isPending }),
    [records, read, start, clear, withdraw, clearAgent, observe, isPending],
  );
  return <FileSaveContext value={value}>{children}</FileSaveContext>;
}

export function useFileSaveOwner() {
  return useContext(FileSaveContext);
}

export function useWithdrawFileSaves(scope: FileSaveScope) {
  const withdraw = useFileSaveOwner()?.withdraw;
  return useCallback(() => withdraw?.(scope, 'withdrawn'), [scope, withdraw]);
}

export function useFileSaveAvailability(
  {
    client,
    agentId,
    viewerId,
    shared,
    runtimeVersion,
    incarnation,
    policyRevision,
  }: Omit<FileSaveScope, 'client'> & {
    readonly client?: AgentFilesClient;
    readonly policyRevision?: number;
  },
  availability: FileSaveAvailability,
) {
  const withdraw = useFileSaveOwner()?.withdraw;
  useLayoutEffect(() => {
    if (client)
      withdraw?.(
        { client, agentId, viewerId, shared, runtimeVersion, incarnation },
        availability,
        policyRevision,
      );
  }, [
    client,
    agentId,
    viewerId,
    shared,
    runtimeVersion,
    incarnation,
    policyRevision,
    availability,
    withdraw,
  ]);
}

export function useFileSaveRecord(
  scope: FileSaveScope,
  path: string | undefined,
  feedback: ObserverFeedback,
) {
  const owner = useFileSaveOwner();
  const { subject, enabled } = useResourceAuthority();
  const matchesViewer = !subject || scope.viewerId === subject;
  const record = path === undefined ? undefined : owner?.records.get(saveKey(scope, path));
  const pending = owner && matchesViewer ? pendingSave(owner.records, scope) : undefined;
  const observe = owner?.observe;
  useLayoutEffect(() => {
    if (observe && enabled && matchesViewer && path) return observe(scope, path, feedback);
  }, [observe, scope, path, feedback, enabled, matchesViewer]);
  return {
    owner,
    record: matchesViewer && record && sameRuntime(record.scope, scope) ? record : undefined,
    pendingPath: pending?.input.path,
    enabled,
  };
}
