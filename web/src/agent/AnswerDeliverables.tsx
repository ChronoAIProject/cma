import { useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type {
  AnswerDeliverable,
  AnswerDeliverables as DeliveryMetadata,
  DeliverableResource,
  TaskAcceptance,
} from '@cma/client';
import { ApiError, DeliverableUnavailable, raceWithAbortSignal } from '@cma/client';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import { useCommand } from '../data/command';
import { useIdentityUncertain } from '../auth/context';
import { resourceScopeId } from '../data/sourceIdentity';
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

type DeliveryAction =
  | { readonly kind: 'download' }
  | { readonly kind: 'verify' }
  | { readonly kind: 'confirm'; readonly taskId: string };

interface ListAttempt {
  readonly access: AnswerDeliveryAccess;
  readonly session: AbortSignal | undefined;
}

function DeliveryRow({
  agentId,
  answerId,
  loaded,
  current,
  initial,
  taskId,
  onTaskDeliveryConfirmed,
}: {
  readonly agentId: string;
  readonly answerId: string;
  readonly loaded: LoadedDeliveries;
  readonly current: ListAttempt | undefined;
  readonly initial: AnswerDeliverable;
  readonly taskId?: string;
  readonly onTaskDeliveryConfirmed?: () => void;
}) {
  const preview = useContext(DeliverablePreviewContext);
  const readDetail = useAgentDetailRequest(agentId);
  const [override, setOverride] = useState<{
    readonly loaded: LoadedDeliveries;
    readonly item: AnswerDeliverable;
    readonly error?: string;
  }>();
  const rowState = override?.loaded === loaded ? override : undefined;
  const item = rowState?.item ?? initial;
  const error = rowState?.error;
  const access = current?.session?.aborted ? undefined : current?.access;
  const canDownload = ['ready', 'unchecked', 'version_changed'].includes(item.status);
  const canConfirm = Boolean(
    taskId && access?.client.confirmTaskDelivery && (canDownload || item.status === 'unavailable'),
  );
  const [hadConfirmation, setHadConfirmation] = useState(false);
  if (current && hadConfirmation !== canConfirm) setHadConfirmation(canConfirm);

  const committed = useRef<{ attempt: ListAttempt; signal: AbortSignal }>(undefined);
  const confirmation = useRef<{ taskId: string; signal: AbortSignal }>(undefined);
  const active = useRef<AbortSignal>(undefined);
  useLayoutEffect(() => {
    if (!current) return;
    const controller = new AbortController();
    const session = current.session;
    const signal = session ? AbortSignal.any([session, controller.signal]) : controller.signal;
    committed.current = { attempt: current, signal };
    return () => {
      controller.abort();
      committed.current = undefined;
    };
  }, [current]);
  useLayoutEffect(() => {
    if (!taskId) return;
    const controller = new AbortController();
    confirmation.current = { taskId, signal: controller.signal };
    return () => {
      controller.abort();
      confirmation.current = undefined;
    };
  }, [taskId]);

  const command = useCommand({
    send: async (
      {
        action,
        access,
        signal: proof,
      }: {
        action: DeliveryAction;
        access: AnswerDeliveryAccess;
        signal: AbortSignal;
        attempt: ListAttempt;
      },
      { signal: commandSignal },
    ) => {
      const signal = AbortSignal.any([proof, commandSignal]);
      signal.throwIfAborted();
      if (action.kind === 'download') {
        const bytes = await readDetail('deliverable-download', signal, (signal) =>
          access.client.downloadAnswerDeliverable(agentId, answerId, item, { signal }),
        );
        signal.throwIfAborted();
        saveDelivery(bytes, item.reference.name);
        return;
      }
      if (action.kind === 'confirm') {
        await raceWithAbortSignal(signal, () => {
          const confirm = access.client.confirmTaskDelivery;
          if (!confirm) throw new DOMException('Confirmation access changed.', 'AbortError');
          return confirm.call(access.client, agentId, answerId, item.id, action.taskId, { signal });
        });
        return;
      }
      const result = await readDetail('deliverable-verification', signal, (signal) =>
        access.client.readAnswerDeliverable(agentId, answerId, item.id, { signal, verify: true }),
      );
      return result.item;
    },
  });
  const acting = command.isPending && command.input?.attempt === current;
  const pendingLabel = command.input?.action.kind === 'download' ? 'Downloading…' : 'Verifying…';
  const canRetry = item.status !== 'ready' || error !== undefined;
  const currentAuthority = () => {
    const authority = committed.current;
    if (!access || !authority || authority.attempt !== current || authority.signal.aborted) return;
    return { access, ...authority };
  };
  async function run(action: DeliveryAction) {
    const admitted = currentAuthority();
    if (
      !admitted ||
      (active.current !== undefined && !active.current.aborted) ||
      (action.kind === 'download' && !canDownload) ||
      (action.kind === 'verify' && !canRetry)
    )
      return;
    let signal = admitted.signal;
    if (action.kind === 'confirm') {
      const task = confirmation.current;
      if (!canConfirm || task?.taskId !== action.taskId || task.signal.aborted) return;
      signal = AbortSignal.any([signal, task.signal]);
    }
    active.current = signal;
    setOverride({ loaded, item });
    try {
      const updated = await command.run({ action, ...admitted, signal });
      if (signal.aborted) return;
      if (updated) setOverride({ loaded, item: updated });
      if (action.kind === 'confirm') onTaskDeliveryConfirmed?.();
    } catch (cause) {
      if (signal.aborted || (cause instanceof DOMException && cause.name === 'AbortError')) return;
      const status = action.kind === 'download' ? downloadFailureStatus(cause) : undefined;
      if (status) setOverride({ loaded, item: { ...item, status } });
      else
        setOverride({
          loaded,
          item,
          error:
            action.kind === 'download' ? 'Download failed; retry' : 'Verification failed; retry',
        });
    } finally {
      if (active.current === signal) active.current = undefined;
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
              access !== undefined &&
              preview.selected?.access === access &&
              preview.selected.answerId === answerId &&
              preview.selected.item.id === item.id
            }
            disabled={!access}
            onClick={(event) => {
              const authority = currentAuthority();
              if (authority)
                preview.open({
                  access: authority.access,
                  answerId,
                  item,
                  trigger: event.currentTarget,
                });
            }}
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
          {error ?? (acting ? pendingLabel : statusText[item.status])}
        </AsyncStatus>
      </div>
      <div className="answer-deliveries__actions">
        {(access ? canConfirm : hadConfirmation) ? (
          <Button
            size="sm"
            disabled={acting || !canConfirm}
            onClick={() => {
              if (taskId) void run({ kind: 'confirm', taskId });
            }}
          >
            Verify required output
          </Button>
        ) : null}
        <Button
          variant="outline"
          size="sm"
          aria-label={`Download ${item.reference.name}`}
          icon={<IconDownloadOutline16 />}
          disabled={!access || acting || !canDownload}
          onClick={() => void run({ kind: 'download' })}
        />
        {canRetry ? (
          <Button
            size="sm"
            aria-label={`Retry ${item.reference.name}`}
            disabled={!access || acting}
            onClick={() => void run({ kind: 'verify' })}
          >
            Retry
          </Button>
        ) : null}
      </div>
    </li>
  );
}

interface AnswerDeliverablesProps {
  readonly answerId: string;
  readonly references: number;
  readonly taskAcceptance?: TaskAcceptance;
  readonly onTaskDeliveryConfirmed?: () => void;
}

export function AnswerDeliverables(props: AnswerDeliverablesProps) {
  const scope = useContext(AnswerDeliveryContext);
  const session = useQuerySession();
  const identityUncertain = useIdentityUncertain();
  if (
    !scope ||
    !props.references ||
    identityUncertain ||
    (session.subject !== undefined && session.subject !== scope.viewerId)
  )
    return null;
  const access = 'client' in scope ? scope : undefined;
  const sourceId = 'kind' in scope ? scope.sourceId : resourceScopeId(scope.client);
  const basis = resourceScopeId(access?.authority);
  if (basis !== null && !session.ready) return null;
  const { agentId, viewerId } = scope;
  const key = JSON.stringify([agentId, viewerId, session.epoch, sourceId, basis, props.answerId]);
  return (
    <ScopedDeliverables {...props} key={key} agentId={agentId} access={access} session={session} />
  );
}

interface LoadedDeliveries {
  readonly kind: 'loaded';
  readonly attempt: ListAttempt;
  readonly metadata: DeliveryMetadata;
}

type ListRead = LoadedDeliveries | { readonly kind: 'failed'; readonly attempt: ListAttempt };

function ScopedDeliverables({
  agentId,
  access,
  session,
  answerId,
  taskAcceptance,
  onTaskDeliveryConfirmed,
}: AnswerDeliverablesProps & {
  readonly agentId: string;
  readonly access: AnswerDeliveryAccess | undefined;
  readonly session: ReturnType<typeof useQuerySession>;
}) {
  const read = useTransientRead();
  const invalidate = useContext(DeliverablePreviewContext)?.invalidate;
  const [container, setContainer] = useState<HTMLDivElement | null>(null);
  const [visibleContainer, setVisibleContainer] = useState<HTMLDivElement | null>(null);
  const visible =
    container !== null &&
    (typeof IntersectionObserver === 'undefined' || visibleContainer === container);
  const restorePosition = useRef<(() => void) | undefined>(undefined);
  const [settled, setSettled] = useState<ListRead>();
  const [retry, setRetry] = useState(0);
  const liveAccess = session.ready ? access : undefined;
  const attempt = useMemo(
    () => (liveAccess ? { access: liveAccess, session: session.signal, retry } : undefined),
    [liveAccess, session.signal, retry],
  );
  const committed = useRef<ListAttempt>(undefined);
  useLayoutEffect(() => {
    committed.current = attempt;
    return () => {
      committed.current = undefined;
    };
  }, [attempt]);
  useLayoutEffect(
    () => () => {
      if (liveAccess) invalidate?.(liveAccess, answerId);
    },
    [answerId, invalidate, liveAccess, session.signal],
  );

  const loaded = settled?.kind === 'loaded' ? settled : undefined;
  const metadata = loaded?.metadata;
  useLayoutEffect(() => {
    restorePosition.current?.();
    restorePosition.current = undefined;
  }, [settled]);
  useEffect(() => {
    if (!container || typeof IntersectionObserver === 'undefined') return;
    const observer = new IntersectionObserver((entries) => {
      setVisibleContainer(entries.some((entry) => entry.isIntersecting) ? container : null);
    });
    observer.observe(container);
    return () => observer.disconnect();
  }, [container]);
  useEffect(() => {
    if (!visible || !attempt || attempt.session?.aborted || settled?.attempt === attempt) return;
    const live = attempt.access;
    const request = read(live.viewerId, (signal) =>
      live.client.answerDeliverables(agentId, answerId, { signal }),
    );
    const isCurrent = () =>
      committed.current === attempt && !attempt.session?.aborted && !request.cancelled;
    void request.result.then(
      (metadata) => {
        if (!isCurrent()) return;
        restorePosition.current = preserveFollowingMessage(container);
        setSettled({
          kind: 'loaded',
          attempt,
          metadata,
        });
      },
      (cause: unknown) => {
        if (isCurrent() && !isTransientReadCancellation(cause, attempt.session)) {
          restorePosition.current = preserveFollowingMessage(container);
          setSettled({ kind: 'failed', attempt });
        }
      },
    );
    return request.cancel;
  }, [visible, attempt, agentId, answerId, container, settled, read]);

  if (!access && !metadata?.items.length) return null;
  const current = metadata && settled?.attempt === attempt ? attempt : undefined;
  const failed = attempt !== undefined && settled?.kind === 'failed' && settled.attempt === attempt;
  const task =
    taskAcceptance?.verdict.status === 'needs_attention' &&
    taskAcceptance.verdict.reason === 'required_deliverables_missing' &&
    taskAcceptance.turn_sequence === metadata?.turn_sequence
      ? taskAcceptance
      : undefined;
  return (
    <div ref={setContainer} className="answer-deliveries">
      {metadata?.items.length ? (
        <h3 className="answer-deliveries__heading">Files from this task</h3>
      ) : null}
      {metadata?.items.length || failed ? (
        <DocsLink view="find-your-outputs">Help finding and downloading outputs</DocsLink>
      ) : null}
      {loaded ? (
        loaded.metadata.items.length ? (
          <ul aria-label="Answer deliverables" className="answer-deliveries__list">
            {loaded.metadata.items.map((item) => (
              <DeliveryRow
                key={item.id}
                agentId={agentId}
                answerId={answerId}
                loaded={loaded}
                current={current}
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
          {failed ? (
            <>
              Deliveries unavailable.{' '}
              <Button
                size="sm"
                onClick={() => {
                  if (attempt && committed.current === attempt && !attempt.session?.aborted)
                    setRetry((value) => value + 1);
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
