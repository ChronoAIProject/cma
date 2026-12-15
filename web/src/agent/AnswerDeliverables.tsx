import { useContext, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { AnswerDeliverable, DeliverableResource, TaskAcceptance } from '@cma/client';
import { ApiError, DeliverableUnavailable } from '@cma/client';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import { useCommand } from '../data/command';
import { useQuerySession } from '../data/queryIdentity';
import { isTransientReadCancellation, useTransientRead } from '../data/transientRead';
import { AsyncStatus } from '../ui/AsyncStatus';
import { AnswerDeliveryContext, type AnswerDeliveryAccess } from './answerDeliveries';
import { Button } from '../ui/Button';
import { IconDownloadOutline16 } from '../ui/icons';
import './AnswerDeliverables.css';
import { DeliverablePreviewContext } from './previewSelection';
import { saveDelivery } from './saveDelivery';
import { DocsLink } from '../services/DocsLink';
import { compensateConversationScroll } from './useConversationScroll';

export const statusText: Record<AnswerDeliverable['status'], string> = {
  ready: 'Ready to download',
  unchecked: 'Verify on download',
  changed: 'File changed since this answer',
  version_changed: 'Document has a newer revision; download keeps this revision',
  missing: 'File deleted',
  denied: 'Access unavailable',
  not_ready: 'Not ready',
  too_large: 'Exceeds the resource limit',
  unavailable: 'Download unavailable; retry',
};

export function downloadFailureStatus(error: unknown): AnswerDeliverable['status'] | undefined {
  if (error instanceof DeliverableUnavailable) return error.status;
  if (!(error instanceof ApiError)) return;
  const statuses: Readonly<Record<string, AnswerDeliverable['status']>> = {
    deliverable_changed: 'changed',
    file_conflict: 'changed',
    file_not_found: 'missing',
    file_too_large: 'too_large',
    file_runtime_not_ready: 'not_ready',
    file_runtime_unsupported: 'unavailable',
    file_unavailable: 'unavailable',
    deliverable_unavailable: 'unavailable',
  };
  return (
    statuses[error.code ?? ''] ?? ([401, 403, 404].includes(error.status) ? 'denied' : undefined)
  );
}

function preserveFollowingMessage(element: HTMLElement | null) {
  const scroller = element?.closest('.agent-surface__conversation');
  if (
    !(scroller instanceof HTMLElement) ||
    scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight <= 48
  )
    return;
  const viewport = scroller.getBoundingClientRect();
  let following = element?.closest('article')?.nextElementSibling;
  for (let count = 0; following && count < 32; count++, following = following.nextElementSibling) {
    const top = following.getBoundingClientRect().top;
    if (top >= viewport.bottom) return;
    if (top < viewport.top) continue;
    const anchor = following;
    const scrollTop = scroller.scrollTop;
    return () => {
      if (anchor.isConnected && Math.abs(scroller.scrollTop - scrollTop) <= 1)
        compensateConversationScroll(scroller, anchor.getBoundingClientRect().top - top);
    };
  }
}

function DeliveryRow({
  access,
  answerId,
  initial,
  taskId,
  onTaskDeliveryConfirmed,
}: {
  readonly access: AnswerDeliveryAccess;
  readonly answerId: string;
  readonly initial: AnswerDeliverable;
  readonly taskId?: string;
  readonly onTaskDeliveryConfirmed?: () => void;
}) {
  const preview = useContext(DeliverablePreviewContext);
  const readDetail = useAgentDetailRequest(access.agentId);
  const [item, setItem] = useState(initial);
  const [error, setError] = useState<string>();
  const active = useRef(false);
  const downloadCommand = useCommand({
    send: async (delivery: AnswerDeliverable, { signal }) => {
      const bytes = await readDetail('deliverable-download', signal, (request) =>
        access.client.downloadAnswerDeliverable(access.agentId, answerId, delivery, {
          signal: request,
        }),
      );
      signal.throwIfAborted();
      saveDelivery(bytes, delivery.reference.name);
    },
  });
  const verifyCommand = useCommand({
    send: async (confirm: boolean, { signal }) => {
      if (confirm && taskId && access.client.confirmTaskDelivery) {
        await access.client.confirmTaskDelivery(access.agentId, answerId, item.id, taskId, {
          signal,
        });
        return undefined;
      }
      const result = await readDetail('deliverable-verification', signal, (request) =>
        access.client.readAnswerDeliverable(access.agentId, answerId, item.id, {
          signal: request,
          verify: true,
        }),
      );
      return result.item;
    },
  });
  const acting = downloadCommand.isPending || verifyCommand.isPending;
  async function download() {
    if (active.current) return;
    active.current = true;
    setError(undefined);
    try {
      await downloadCommand.run(item);
    } catch (cause) {
      if (!(cause instanceof DOMException && cause.name === 'AbortError')) {
        const status = downloadFailureStatus(cause);
        if (status) setItem({ ...item, status });
        else setError('Download failed; retry');
      }
    } finally {
      active.current = false;
    }
  }
  async function verify(confirm: boolean) {
    if (active.current) return;
    active.current = true;
    setError(undefined);
    try {
      const result = await verifyCommand.run(confirm);
      if (result) setItem(result);
      else onTaskDeliveryConfirmed?.();
    } catch (cause) {
      if (!(cause instanceof DOMException && cause.name === 'AbortError'))
        setError('Verification failed; retry');
    } finally {
      active.current = false;
    }
  }
  return (
    <li className="answer-deliveries__row">
      <span className="answer-deliveries__type" aria-hidden="true">
        {item.reference.name.split('.').at(-1)?.slice(0, 5).toUpperCase() || 'FILE'}
      </span>
      <div className="answer-deliveries__detail">
        {preview ? (
          <button
            type="button"
            className="answer-deliveries__name"
            aria-label={`Preview ${item.reference.name}`}
            aria-pressed={
              preview.selected?.access === access &&
              preview.selected.answerId === answerId &&
              preview.selected.item.id === item.id
            }
            onClick={(event) =>
              preview.open({ access, answerId, item, trigger: event.currentTarget })
            }
          >
            {item.reference.name}
          </button>
        ) : (
          <span className="answer-deliveries__name">{item.reference.name}</span>
        )}
        <span className="answer-deliveries__metadata">
          {item.reference.resource.kind === 'live_file'
            ? 'Live file'
            : item.reference.resource.kind === 'agent_artifact'
              ? 'Published artifact'
              : `Document revision ${item.reference.resource.revision}`}{' '}
          · {item.reference.size_bytes.toLocaleString()} bytes
        </span>
        <AsyncStatus as="span" className="answer-deliveries__status" live="polite">
          {error ??
            (downloadCommand.isPending
              ? 'Downloading…'
              : verifyCommand.isPending
                ? 'Verifying…'
                : statusText[item.status])}
        </AsyncStatus>
      </div>
      <div className="answer-deliveries__actions">
        {taskId &&
        access.client.confirmTaskDelivery &&
        ['ready', 'unchecked', 'version_changed', 'unavailable'].includes(item.status) ? (
          <Button size="sm" disabled={acting} onClick={() => void verify(true)}>
            Verify required output
          </Button>
        ) : null}
        <Button
          variant="outline"
          size="sm"
          aria-label={`Download ${item.reference.name}`}
          icon={<IconDownloadOutline16 />}
          disabled={acting || !['ready', 'unchecked', 'version_changed'].includes(item.status)}
          onClick={() => void download()}
        />
        {item.status !== 'ready' || error ? (
          <Button
            size="sm"
            aria-label={`Retry ${item.reference.name}`}
            disabled={acting}
            onClick={() => void verify(false)}
          >
            Retry
          </Button>
        ) : null}
      </div>
    </li>
  );
}

export function AnswerDeliverables({
  answerId,
  references,
  taskAcceptance,
  onTaskDeliveryConfirmed,
}: {
  readonly answerId: string;
  readonly references: number;
  readonly taskAcceptance?: TaskAcceptance;
  readonly onTaskDeliveryConfirmed?: () => void;
}) {
  const access = useContext(AnswerDeliveryContext);
  const { ready: sessionReady, signal: sessionSignal } = useQuerySession();
  const read = useTransientRead();
  const invalidate = useContext(DeliverablePreviewContext)?.invalidate;
  useEffect(
    () => () => {
      if (access) invalidate?.(access);
    },
    [access, invalidate],
  );
  const container = useRef<HTMLDivElement>(null);
  const restorePosition = useRef<(() => void) | undefined>(undefined);
  const [visible, setVisible] = useState(() => typeof IntersectionObserver === 'undefined');
  const [loaded, setLoaded] = useState<{
    access: AnswerDeliveryAccess;
    answerId: string;
    attempt: number;
    items: readonly AnswerDeliverable[];
    turnSequence: number;
  }>();
  const [failed, setFailed] = useState<AnswerDeliveryAccess>();
  const [attempt, setAttempt] = useState(0);
  useLayoutEffect(() => {
    restorePosition.current?.();
    restorePosition.current = undefined;
  }, [loaded]);
  useEffect(() => {
    if (!access || !references || typeof IntersectionObserver === 'undefined') return;
    const observer = new IntersectionObserver((entries) => {
      setVisible(entries.some((entry) => entry.isIntersecting));
    });
    if (container.current) observer.observe(container.current);
    return () => observer.disconnect();
  }, [access, references]);
  useEffect(() => {
    if (
      !visible ||
      !sessionReady ||
      sessionSignal?.aborted ||
      !access ||
      !references ||
      (loaded?.access === access && loaded.answerId === answerId && loaded.attempt === attempt)
    )
      return;
    const request = read(undefined, (signal) =>
      access.client.answerDeliverables(access.agentId, answerId, { signal }),
    );
    let current = true;
    void request.result.then(
      (result) => {
        if (!current || sessionSignal?.aborted) return;
        restorePosition.current = preserveFollowingMessage(container.current);
        setLoaded({
          access,
          answerId,
          attempt,
          items: result.items,
          turnSequence: result.turn_sequence,
        });
      },
      (cause: unknown) => {
        if (current && !isTransientReadCancellation(cause, sessionSignal)) setFailed(access);
      },
    );
    return () => {
      current = false;
      request.cancel();
    };
  }, [visible, access, answerId, references, attempt, loaded, read, sessionReady, sessionSignal]);
  if (!access || !references) return null;
  const items =
    loaded?.access === access && loaded.answerId === answerId ? loaded.items : undefined;
  const task =
    taskAcceptance?.verdict.status === 'needs_attention' &&
    taskAcceptance.verdict.reason === 'required_deliverables_missing' &&
    taskAcceptance.turn_sequence === loaded?.turnSequence
      ? taskAcceptance
      : undefined;
  return (
    <div ref={container} className="answer-deliveries">
      {items?.length ? <h3 className="answer-deliveries__heading">Files from this task</h3> : null}
      {items?.length || failed === access ? (
        <DocsLink view="find-your-outputs">Help finding and downloading outputs</DocsLink>
      ) : null}
      {items ? (
        items.length ? (
          <ul aria-label="Answer deliverables" className="answer-deliveries__list">
            {items.map((item) => (
              <DeliveryRow
                key={item.id}
                access={access}
                answerId={answerId}
                initial={item}
                taskId={
                  task?.unconfirmed_outputs.some((output) =>
                    sameOutput(output, item.reference.resource),
                  )
                    ? task.task_id
                    : undefined
                }
                onTaskDeliveryConfirmed={onTaskDeliveryConfirmed}
              />
            ))}
          </ul>
        ) : null
      ) : (
        <AsyncStatus className="answer-deliveries__pending" live="polite">
          {failed === access ? (
            <>
              Deliveries unavailable.{' '}
              <Button
                size="sm"
                onClick={() => {
                  setFailed(undefined);
                  setAttempt((value) => value + 1);
                }}
              >
                Retry deliveries
              </Button>
            </>
          ) : (
            'Checking answer deliveries…'
          )}
        </AsyncStatus>
      )}
    </div>
  );
}

function sameOutput(left: DeliverableResource, right: DeliverableResource): boolean {
  if (left.kind === 'live_file') return right.kind === left.kind && left.path === right.path;
  if (left.kind === 'document')
    return right.kind === left.kind && left.id === right.id && left.revision === right.revision;
  return right.kind === left.kind && left.id === right.id;
}
