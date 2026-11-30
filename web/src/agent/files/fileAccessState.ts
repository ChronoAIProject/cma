import { useCallback, useRef, useState } from 'react';
import { AgentFileError } from '../../api/agentFiles';

const RUNTIME_UNAVAILABLE_CODES = new Set([
  'file_runtime_not_ready',
  'file_runtime_unsupported',
  'file_unavailable',
  'runtime_request_capacity_exhausted',
  'runtime_stream_capacity_exhausted',
]);

export type FileBlockReason = 'denied' | 'runtime_unavailable' | 'read_only';

function isDeniedFileError(error: AgentFileError): boolean {
  return (
    (error.status === 403 && error.code !== 'file_rename_permission') ||
    error.status === 401 ||
    error.code === 'resource_not_found'
  );
}

export function isAccessDeniedError(cause: unknown): cause is AgentFileError {
  return cause instanceof AgentFileError && isDeniedFileError(cause);
}

export function isRuntimeUnavailableError(cause: unknown): cause is AgentFileError {
  if (!(cause instanceof AgentFileError) || isDeniedFileError(cause)) return false;
  return (
    (cause.code !== undefined && RUNTIME_UNAVAILABLE_CODES.has(cause.code)) ||
    [502, 503, 504].includes(cause.status)
  );
}

export function fileAccessErrorMessage(cause: unknown): string {
  if (cause instanceof AgentFileError) {
    if (cause.code === 'file_runtime_unsupported')
      return 'File browsing requires the latest Sandbox runtime. The owner can update it from Sandbox details when the Agent is idle.';
    if (cause.code === 'file_runtime_not_ready') return 'The Agent runtime is not ready.';
    if (
      cause.code === 'file_unavailable' &&
      cause.message === 'Files could not be accessed. Try again.'
    )
      return 'Filesystem access is temporarily unavailable.';
    return cause.message;
  }
  return cause instanceof Error ? cause.message : 'Files could not be accessed. Try again.';
}

export function fileBlockReason(state: {
  readonly denied: boolean;
  readonly runtimeUnavailable: boolean;
  readonly readOnly: boolean;
}): FileBlockReason | undefined {
  if (state.denied) return 'denied';
  if (state.runtimeUnavailable) return 'runtime_unavailable';
  if (state.readOnly) return 'read_only';
  return undefined;
}

export function fileBlockLabel(reason: FileBlockReason): string {
  switch (reason) {
    case 'denied':
      return 'Access unavailable';
    case 'runtime_unavailable':
      return 'Runtime unavailable';
    case 'read_only':
      return 'View only';
  }
}

export function useFileAccessState({
  readOnly,
  onDenied,
  onRuntimeUnavailable,
}: {
  readonly readOnly: boolean;
  readonly onDenied: (cause: AgentFileError, download: boolean) => void;
  readonly onRuntimeUnavailable: () => void;
}) {
  const [denied, setDenied] = useState(false);
  const [runtimeUnavailable, setRuntimeUnavailable] = useState(false);
  const runtimeUnavailableRef = useRef(false);
  const [error, setErrorState] = useState<string>();
  // A preview read does not bring the directory listing up to date.
  const [renameRefreshPath, setRenameRefreshPath] = useState<string>();
  // A later successful listing of the failed folder clears its alert (#2268).
  const listingFailure = useRef<string | undefined>(undefined);
  const setError = useCallback((message?: string) => {
    listingFailure.current = undefined;
    setErrorState(message);
  }, []);
  const markRuntimeReady = useCallback(() => {
    runtimeUnavailableRef.current = false;
    setRuntimeUnavailable(false);
  }, []);
  const markListingSuccess = useCallback(
    (path: string) => {
      const wasUnavailable = runtimeUnavailableRef.current;
      markRuntimeReady();
      setRenameRefreshPath((pending) => (pending === path ? undefined : pending));
      if (listingFailure.current === path || wasUnavailable) setError(undefined);
    },
    [markRuntimeReady, setError],
  );
  const handleAccessFailure = useCallback(
    (cause: unknown, download: boolean) => {
      if (isAccessDeniedError(cause)) {
        setDenied(true);
        setRenameRefreshPath(undefined);
        markRuntimeReady();
        onDenied(cause, download);
      } else if (isRuntimeUnavailableError(cause)) {
        runtimeUnavailableRef.current = true;
        setRuntimeUnavailable(true);
        onRuntimeUnavailable();
      }
    },
    [markRuntimeReady, onDenied, onRuntimeUnavailable],
  );
  const failure = useCallback(
    (cause: unknown, download = false) => {
      setError(fileAccessErrorMessage(cause));
      handleAccessFailure(cause, download);
    },
    [handleAccessFailure, setError],
  );
  const markListingFailure = useCallback(
    (path: string, cause: unknown, afterRename = false) => {
      if (afterRename && !isAccessDeniedError(cause)) {
        setRenameRefreshPath(path);
        handleAccessFailure(cause, false);
        return;
      }
      failure(cause);
      listingFailure.current = path;
    },
    [failure, handleAccessFailure],
  );
  const blockReason = fileBlockReason({ denied, runtimeUnavailable, readOnly });
  return {
    denied,
    error,
    renameRefreshPath,
    blockReason,
    blocked: blockReason !== undefined,
    setError,
    markRuntimeReady,
    markListingSuccess,
    markListingFailure,
    failure,
  };
}
