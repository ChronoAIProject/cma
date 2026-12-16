import { useCallback, useContext, useEffect, useRef, useState, type RefObject } from 'react';
import { AgentFileError, type AgentFileContent } from '../../api/agentFiles';
import {
  fileSaveConflict,
  fileSaveRecoveryReason,
  isFileSaveDenial,
  unconfirmedFileSave,
  useFileSaveRecord,
  type FileSaveScope,
} from '../../data/agentFiles/save';
import type { useAgentFileReads } from '../../data/agentFiles/reads';
import { useFileSaveReadAccess } from './useFileSaveReadAccess';
import { textContent } from './FilePreview';
import { useHiddenFileSave } from './useHiddenFileSave';
import type { AgentComputerObservation } from '../environment/observation';
import { DeliverablePreviewContext } from '../previewSelection';

export function useFileWorkspaceSave({
  scope,
  observation,
  policyRevision,
  active,
  visible,
  retainable,
  writable,
  path,
  content,
  draft,
  mutation,
  setContent,
  setDraft,
  setError,
  setNotice,
  failure,
  reads,
  listing: { directory, load, lifetime },
}: {
  readonly scope: FileSaveScope;
  readonly observation?: AgentComputerObservation;
  readonly policyRevision?: number;
  readonly active: boolean;
  readonly visible: boolean;
  readonly retainable: boolean;
  readonly writable: boolean;
  readonly path: string | undefined;
  readonly content: AgentFileContent | undefined;
  readonly draft: string | undefined;
  readonly mutation: RefObject<boolean>;
  readonly setContent: (next: AgentFileContent) => void;
  readonly setDraft: (text: string) => void;
  readonly setError: (message?: string) => void;
  readonly setNotice: (message?: string) => void;
  readonly failure: (cause: unknown) => void;
  readonly reads: ReturnType<typeof useAgentFileReads>;
  readonly listing: {
    readonly directory: string;
    readonly lifetime: RefObject<AbortController | undefined>;
    readonly load: (path: string, signal?: AbortSignal) => Promise<boolean>;
  };
}) {
  const hasEditor = path !== undefined && content?.path === path && draft !== undefined;
  const previewOpen = useContext(DeliverablePreviewContext)?.selected !== undefined;
  const shown = visible && active && !previewOpen;
  const recoveryAvailable =
    !!observation && retainable && hasEditor && draft !== textContent(content);
  const { owner, record, enabled, pendingPath } = useFileSaveRecord(
    scope,
    path,
    shown && hasEditor ? 'inline' : recoveryAvailable ? 'recovery' : 'background',
  );
  const recovery =
    enabled && recoveryAvailable && record?.kind === 'settled' && record.feedback === 'recovery'
      ? fileSaveRecoveryReason(record.outcome)
      : undefined;
  const editor = useHiddenFileSave(
    observation,
    recovery,
    recovery !== undefined ? record?.id : undefined,
    shown,
  );
  const refusal = refusedWrite(record);
  const readAccess = useFileSaveReadAccess({
    active: active && visible && enabled,
    saveId: refusal?.id,
    path: refusal?.input.path,
    reads,
    onReadDenied: failure,
    onReadConfirmed: (value) => {
      if (!refusal) return;
      if (value) setContent(value);
      setDraft(refusal.input.text);
      setError(refusal.error.message);
    },
  });
  const pending = pendingPath !== undefined;
  const [retained, setRetained] = useState(false);
  const recoveredDigest = useRef<string | undefined>(undefined);
  const applied = useRef<string | undefined>(undefined);
  const canRetain = retainable && hasEditor;
  if (canRetain && record?.kind === 'pending' && !retained) setRetained(true);
  if (retained && !canRetain) setRetained(false);

  const reportConflict = useCallback(
    (originalDigest: string) => {
      recoveredDigest.current = originalDigest;
      failure(new AgentFileError(fileSaveConflict, 409, 'file_conflict'));
    },
    [failure],
  );

  useEffect(() => {
    if (
      refusal ||
      !record ||
      record.kind !== 'settled' ||
      record.feedback === 'waiting' ||
      !hasEditor ||
      !enabled ||
      applied.current === record.id
    )
      return;
    applied.current = record.id;
    const { outcome } = record;
    if (outcome.kind === 'saved') {
      if (record.input.originalDigest === (recoveredDigest.current ?? content?.sha256))
        setContent(outcome.content);
      recoveredDigest.current = undefined;
      owner?.clear(scope, record.input.path, record.id);
      if (record.feedback === 'inline') setNotice('File saved.');
      const parent = outcome.content.path.split('/').slice(0, -1).join('/');
      if (active && visible && parent === directory && lifetime.current)
        void load(parent, lifetime.current.signal);
    } else if (
      content &&
      content.sha256 !== record.input.originalDigest &&
      textContent(content) !== record.input.text
    ) {
      setDraft(record.input.text);
      reportConflict(record.input.originalDigest);
    } else if (record.feedback === 'inline') {
      if (outcome.kind === 'rejected') failure(outcome.error);
      else setError(unconfirmedFileSave);
    }
  }, [
    active,
    content,
    enabled,
    failure,
    hasEditor,
    owner,
    record,
    reportConflict,
    directory,
    lifetime,
    load,
    refusal,
    scope,
    setContent,
    setDraft,
    setError,
    setNotice,
    visible,
  ]);

  function applyTextRead(value: AgentFileContent) {
    const record = enabled ? owner?.read(scope, value.path) : undefined;
    if (record?.kind === 'settled' && record.outcome.kind === 'saved') {
      const confirmed =
        value.sha256 === record.input.originalDigest ? record.outcome.content : value;
      recoveredDigest.current = undefined;
      setContent(confirmed);
      if (record.feedback !== 'waiting') owner?.clear(scope, value.path, record.id);
      return textContent(confirmed);
    }

    setContent(value);
    const text = textContent(value);
    if (
      record?.kind === 'pending' &&
      record.input.path === value.path &&
      record.input.originalDigest === value.sha256
    )
      return record.input.text;
    if (
      record?.kind !== 'settled' ||
      record.input.path !== value.path ||
      record.feedback === 'waiting'
    )
      return text;
    if (record.input.text === text) {
      owner?.clear(scope, value.path, record.id);
      return text;
    }
    applied.current = record.id;
    if (value.sha256 !== record.input.originalDigest) {
      reportConflict(record.input.originalDigest);
    } else if (record.feedback === 'inline' && record.outcome.kind === 'rejected') {
      failure(record.outcome.error);
    }
    return record.input.text;
  }

  function discard(filePath: string | undefined) {
    recoveredDigest.current = undefined;
    if (filePath === undefined) return;
    const current = owner?.read(scope, filePath);
    if (current?.kind === 'settled') owner?.clear(scope, filePath, current.id);
  }

  function save() {
    if (
      !enabled ||
      !active ||
      !visible ||
      !writable ||
      readAccess.readOnly ||
      mutation.current ||
      !path ||
      !content ||
      content.path !== path ||
      draft === undefined ||
      draft === textContent(content)
    )
      return;
    if (
      owner?.start(scope, {
        path,
        originalDigest: recoveredDigest.current ?? content.sha256,
        text: draft,
        policyRevision,
      })
    ) {
      setError(undefined);
      setNotice(undefined);
    }
  }

  return {
    editor,
    save,
    applyTextRead,
    discard,
    pending,
    ...readAccess,
    requiresReadCheck: (filePath: string) => !!refusedWrite(owner?.read(scope, filePath)),
    pendingPath,
    isPending: () => owner?.isPending(scope) ?? false,
    retainEditor: canRetain && retained,
  };
}

function refusedWrite(record: ReturnType<typeof useFileSaveRecord>['record']) {
  if (
    record?.kind === 'settled' &&
    record.outcome.kind === 'rejected' &&
    isFileSaveDenial(record.outcome.error)
  )
    return { id: record.id, input: record.input, error: record.outcome.error };
}
