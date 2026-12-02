import { useEffect, useMemo, useRef, useState } from 'react';
import { ApiError, ProtocolError, type RetainedOutput, type RetainedOutputPage } from '@cma/client';
import type { CmaWebClient } from '../../api/client';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from '../resourceQuery';

export interface RetainedOutputAccess {
  readonly client: CmaWebClient;
  readonly agentId: string;
  readonly viewerId: string;
  readonly authority?: object;
}
interface Reading {
  readonly output?: RetainedOutput;
  readonly content: string;
  readonly next?: string;
  readonly loading: boolean;
  readonly error?: string;
}

function append(
  previous: Reading,
  page: RetainedOutputPage,
  agentId: string,
  turn: string,
): Reading {
  const output = page.output;
  const offset = new TextEncoder().encode(previous.content).length;
  if (output === null) {
    if (offset || page.content || page.next || page.offset)
      throw new ProtocolError('Retained output disappeared during retrieval');
    return { content: '', loading: false };
  }
  const end = offset + new TextEncoder().encode(page.content).length;
  if (
    output.agent_id !== agentId ||
    String(output.turn_sequence) !== turn ||
    !output.partial ||
    (previous.output !== undefined && JSON.stringify(previous.output) !== JSON.stringify(output)) ||
    page.offset !== offset ||
    end > output.byte_length ||
    output.byte_length > 1024 * 1024 ||
    page.content.length === 0 ||
    new TextEncoder().encode(page.content).length > 512 * 1024 ||
    (page.next !== null) !== end < output.byte_length ||
    page.next === previous.next
  )
    throw new ProtocolError('Retained output chunks do not identify one complete prefix');
  return {
    output,
    content: previous.content + page.content,
    next: page.next ?? undefined,
    loading: page.next !== null,
  };
}

export function useRetainedOutputRead(
  access: RetainedOutputAccess | undefined,
  turn: string | undefined,
) {
  const { client, agentId, viewerId, authority } = access ?? {};
  const queries = useResourceQueryClient();
  const { enabled: ready, epoch, session, subject } = useResourceAuthority();
  const enabled = ready && (subject === undefined || subject === viewerId);
  const scope = useMemo(
    () => ({ client, agentId, viewerId, authority, turn, epoch, session, enabled }),
    [client, agentId, viewerId, authority, turn, epoch, session, enabled],
  );
  const [revision, setRevision] = useState(0);
  const retry = useMemo(() => () => setRevision((value) => value + 1), []);
  const saved = useRef<{ scope: object; value: Reading } | undefined>(undefined);
  const [state, setState] = useState<{ scope: object; value: Reading }>();
  useEffect(() => {
    const read = client?.readRetainedOutput;
    if (!read || !agentId || !viewerId || !turn || !enabled) return;
    const request = new AbortController();
    const scopeSignal = session ? AbortSignal.any([request.signal, session]) : request.signal;
    let current =
      saved.current?.scope === scope ? saved.current.value : { content: '', loading: true };
    // A verified completed immutable prefix never needs another content read.
    if (current.output && !current.next && !current.error) return;
    const publish = () => {
      if (scopeSignal.aborted) return;
      saved.current = { scope, value: current };
      setState(saved.current);
    };
    current = { ...current, loading: true, error: undefined };
    publish();
    void (async () => {
      try {
        for (let pages = 0; pages < 33; pages += 1) {
          const queryKey = [
            viewerId,
            'retained-output',
            epoch,
            agentId,
            turn,
            resourceScopeId(client),
            resourceScopeId(authority),
            resourceScopeId(request.signal),
            current.next ?? null,
          ];
          let page: RetainedOutputPage;
          try {
            const cursor = current.next;
            page = await queries.fetchQuery({
              queryKey,
              queryFn: ({ signal }) =>
                read(agentId, {
                  availability: { available: true },
                  cursor,
                  signal: AbortSignal.any([scopeSignal, signal]),
                }),
              retry: false,
              gcTime: Infinity,
              staleTime: 0,
              networkMode: 'always',
            });
          } finally {
            queries.removeQueries({ queryKey, exact: true });
          }
          if (scopeSignal.aborted) return;
          current = append(current, page, agentId, turn);
          publish();
          if (!current.next) return;
        }
        throw new ProtocolError('Retained output exceeded its page bound');
      } catch (error) {
        if (scopeSignal.aborted) return;
        if (error instanceof ApiError && [401, 403, 404, 409].includes(error.status)) {
          current = { content: '', loading: false };
        } else {
          current = {
            ...current,
            loading: false,
            error: 'Retained partial output could not be fully loaded.',
          };
        }
        publish();
      }
    })();
    return () => request.abort();
  }, [
    client,
    agentId,
    viewerId,
    authority,
    scope,
    turn,
    revision,
    enabled,
    epoch,
    queries,
    session,
  ]);
  const value = state?.scope === scope ? state.value : undefined;
  return { value, retry };
}
