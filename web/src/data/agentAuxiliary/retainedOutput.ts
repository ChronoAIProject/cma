import { useEffect, useMemo, useRef, useState } from 'react';
import { ApiError, ProtocolError, type RetainedOutput, type RetainedOutputPage } from '@cma/client';
import { isCancelledError } from '@tanstack/react-query';
import type { CmaWebClient } from '../../api/client';
import { useResourceAuthority } from '../resourceQuery';
import { useTransientRead } from '../transientRead';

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
  const start = useTransientRead();
  const { enabled: ready, subject } = useResourceAuthority();
  const enabled = ready && (subject === undefined || subject === viewerId);
  const scope = useMemo(
    () => ({ client, agentId, viewerId, authority, turn, start, enabled }),
    [client, agentId, viewerId, authority, turn, start, enabled],
  );
  const [revision, setRevision] = useState(0);
  const retry = useMemo(() => () => setRevision((value) => value + 1), []);
  const saved = useRef<{ scope: object; value: Reading } | undefined>(undefined);
  const [state, setState] = useState<{ scope: object; value: Reading }>();
  useEffect(() => {
    const deliverables = client?.deliverables;
    const read = deliverables?.retainedOutput;
    if (!read || !agentId || !viewerId || !turn || !enabled) return;
    let current =
      saved.current?.scope === scope ? saved.current.value : { content: '', loading: true };
    // A verified completed immutable prefix never needs another content read.
    if (current.output && !current.next && !current.error) return;
    const publish = () => {
      saved.current = { scope, value: current };
      setState(saved.current);
    };
    current = { ...current, loading: true, error: undefined };
    publish();
    const request = start(viewerId, async (signal) => {
      try {
        for (let pages = 0; pages < 33; pages += 1) {
          const cursor = current.next;
          const page = await read.call(deliverables, agentId, {
            availability: { available: true },
            cursor,
            signal,
          });
          signal.throwIfAborted();
          current = append(current, page, agentId, turn);
          publish();
          if (!current.next) return;
        }
        throw new ProtocolError('Retained output exceeded its page bound');
      } catch (error) {
        signal.throwIfAborted();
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
    });
    // Cancellation and authority changes leave the last verified prefix available to this scope.
    void request.result.catch((error: unknown) => {
      if (!(error instanceof DOMException && error.name === 'AbortError')) {
        // TanStack rejects removed queries independently of the reader.
        if (!isCancelledError(error)) console.warn('Retained output read did not settle.');
      }
    });
    return request.cancel;
  }, [client, agentId, viewerId, scope, turn, revision, enabled, start]);
  const value = state?.scope === scope ? state.value : undefined;
  return { value, retry };
}
