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
}

type Outcome =
  | { readonly kind: 'saved'; readonly content: AgentFileContent }
  | { readonly kind: 'rejected'; readonly error: AgentFileError }
  | { readonly kind: 'uncertain' };

type SaveRecord = {
  readonly id: string;
  readonly scope: FileSaveScope;
  readonly input: FileSaveInput;
} & (
  | { readonly kind: 'pending'; readonly cancel: () => void }
  | {
      readonly kind: 'settled';
      readonly outcome: Outcome;
      readonly feedback: 'waiting' | 'inline' | 'toast';
    }
);

const saveKey = ({ client, viewerId, shared, agentId }: FileSaveScope) =>
  JSON.stringify([resourceScopeId(client), viewerId, shared, agentId]);

const sameRuntime = (a: FileSaveScope, b: FileSaveScope) =>
  a.runtimeVersion === b.runtimeVersion &&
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
  readonly start: (scope: FileSaveScope, input: FileSaveInput) => boolean;
  readonly clear: (scope: FileSaveScope, id: string) => void;
  readonly withdraw: (scope: FileSaveScope, denied: boolean) => void;
  readonly observe: (scope: FileSaveScope, path: string, visible: boolean) => () => void;
  readonly isPending: (scope: FileSaveScope) => boolean;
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
  const observers = useRef(new Set<{ key: string; path: string; visible: boolean }>());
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
    (scope: FileSaveScope, id: string) => {
      const key = saveKey(scope);
      const record = current.current.get(key);
      if (record?.id !== id) return;
      if (record.kind === 'pending') record.cancel();
      saveRecord(key);
    },
    [saveRecord],
  );

  useLayoutEffect(
    () => () => {
      for (const record of current.current.values()) {
        if (record.kind === 'pending') record.cancel();
      }
      current.current = new Map();
      invalidateToasts({ resource: toastResource });
    },
    [authority],
  );

  const start = useCallback(
    (scope: FileSaveScope, input: FileSaveInput) => {
      if (!enabled || scope.client !== client || (subject && scope.viewerId !== subject))
        return false;
      const key = saveKey(scope);
      if (current.current.get(key)?.kind === 'pending') return false;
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
        const retained =
          outcome.kind === 'rejected' && isFileSaveDenial(outcome.error)
            ? { ...input, text: '' }
            : input;
        saveRecord(key, {
          id,
          scope,
          input: retained,
          kind: 'settled',
          outcome,
          feedback: 'waiting',
        });
      };
      void command.result.then(finish, (cause: unknown) => {
        const error = safeRejection(cause);
        finish(error ? { kind: 'rejected', error } : { kind: 'uncertain' });
      });
      return true;
    },
    [client, enabled, saveRecord, startCommand, subject],
  );

  const withdraw = useCallback(
    (scope: FileSaveScope, denied: boolean) => {
      for (const record of current.current.values()) {
        if (record.scope.agentId !== scope.agentId || record.scope.shared !== scope.shared)
          continue;
        if (
          denied ||
          saveKey(record.scope) !== saveKey(scope) ||
          !sameRuntime(record.scope, scope)
        ) {
          clear(record.scope, record.id);
          invalidateToasts({ resource: toastResource });
        }
      }
    },
    [clear],
  );

  const isPending = useCallback(
    (scope: FileSaveScope) => current.current.get(saveKey(scope))?.kind === 'pending',
    [],
  );
  const observe = useCallback((scope: FileSaveScope, path: string, visible: boolean) => {
    const observer = { key: saveKey(scope), path, visible };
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
        (observer) => observer.key === key && observer.path === record.input.path,
      );
      const inline = matching.some((observer) => observer.visible);
      if (!inline) {
        const scope = {
          viewerId: subject ?? record.scope.viewerId ?? null,
          authEpoch: epoch,
          resource: toastResource,
          stateRevision: record.id,
        };
        const { outcome } = record;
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
      if (
        matching.length === 0 &&
        (record.outcome.kind === 'saved' ||
          (record.outcome.kind === 'rejected' && isFileSaveDenial(record.outcome.error)))
      )
        saveRecord(key);
      else saveRecord(key, { ...record, feedback: inline ? 'inline' : 'toast' });
    }
  }, [enabled, epoch, records, saveRecord, subject]);

  const value = useMemo(
    () => ({ records, start, clear, withdraw, observe, isPending }),
    [records, start, clear, withdraw, observe, isPending],
  );
  return <FileSaveContext value={value}>{children}</FileSaveContext>;
}

export function useFileSaveOwner() {
  return useContext(FileSaveContext);
}

export function useFileSaveRecord(
  scope: FileSaveScope,
  path: string | undefined,
  visible: boolean,
) {
  const owner = useFileSaveOwner();
  const { subject, enabled } = useResourceAuthority();
  const matchesViewer = !subject || scope.viewerId === subject;
  const record = owner?.records.get(saveKey(scope));
  const observe = owner?.observe;
  useLayoutEffect(() => {
    if (observe && enabled && matchesViewer && path) return observe(scope, path, visible);
  }, [observe, scope, path, visible, enabled, matchesViewer]);
  return {
    owner,
    record: matchesViewer && record && sameRuntime(record.scope, scope) ? record : undefined,
    enabled,
  };
}
