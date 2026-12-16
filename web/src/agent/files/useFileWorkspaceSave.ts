import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { AgentFileError, type AgentFileContent } from '../../api/agentFiles';
import {
  fileSaveConflict,
  isFileSaveDenial,
  unconfirmedFileSave,
  useFileSaveRecord,
  type FileSaveScope,
} from '../../data/agentFiles/save';
import { textContent } from './FilePreview';

export function useFileWorkspaceSave({
  scope,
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
  onWriteRefused,
  listing: { directory, load, lifetime },
}: {
  readonly scope: FileSaveScope;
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
  readonly onWriteRefused: (original: AgentFileContent, error: AgentFileError) => void;
  readonly listing: {
    readonly directory: string;
    readonly lifetime: RefObject<AbortController | undefined>;
    readonly load: (path: string, signal?: AbortSignal) => Promise<boolean>;
  };
}) {
  const hasEditor = path !== undefined && content?.path === path && draft !== undefined;
  const { owner, record, enabled, pendingPath } = useFileSaveRecord(
    scope,
    path,
    visible && active && hasEditor,
  );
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
    } else if (outcome.kind === 'rejected' && isFileSaveDenial(outcome.error) && content) {
      onWriteRefused(content, outcome.error);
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
    onWriteRefused,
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
    if (record.outcome.kind === 'rejected' && isFileSaveDenial(record.outcome.error)) {
      applied.current = record.id;
      onWriteRefused(value, record.outcome.error);
      return record.input.text;
    }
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
      })
    ) {
      setError(undefined);
      setNotice(undefined);
    }
  }

  return {
    save,
    applyTextRead,
    discard,
    pending,
    writeRefused:
      record?.kind === 'settled' &&
      record.outcome.kind === 'rejected' &&
      isFileSaveDenial(record.outcome.error),
    pendingPath,
    isPending: () => owner?.isPending(scope) ?? false,
    retainEditor: canRetain && retained,
  };
}
