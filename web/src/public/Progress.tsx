import styles from './Preparation.module.css';
import { useBootstrapRead } from '../data/bootstrapRead';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Presence } from '../ui/Presence';
import { useEffect, useLayoutEffect, useMemo, useState } from 'react';
import type { Launch, TriggerPreview } from '@cma/client';
import { AgentMascot } from '../brand/AgentMascot';
import type { AgentVisualAction } from '../brand/agentVisual';
import { Alert } from '../ui/Alert';
import progressStyles from './Progress.module.css';
import { Badge } from '../ui/Badge';
import { Button } from '../ui/Button';
import { SkeletonRows } from '../ui/Skeleton';
import { IconCopyOutline16 } from '../ui/icons';
import type { StatusTone } from '../vocabulary/status';
import { blockedStates, requestStates } from '../vocabulary/states';
import { failureRemediation } from '../vocabulary/errors';
import { publicCopy } from '../vocabulary/needs';
import { type AppRouter } from '../routing/routes';
import type { PublicClient } from './client';
import { ReviewCard } from './ReviewCard';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import type { ConnectionTarget } from '../connections/client';
import { useRecordedProgress } from './useRecordedProgress';
import { createIntent } from './intent';
import { LaunchProgress } from './LaunchProgress';
import { Details } from './Details';
import { WhatHappensNext } from './WhatHappensNext';

export function PreparationHeading({
  title,
  subtitle,
  action = 'preparing',
  reserveSubtitle = false,
}: {
  readonly title: string;
  readonly subtitle?: string;
  readonly action?: AgentVisualAction;
  readonly reserveSubtitle?: boolean;
}) {
  // Entry and Progress are keyed by route. Polling must not restart the motion.
  const scope = useMemo(() => ({}), []);
  return (
    <header className={styles.heading} data-reserve-subtitle={reserveSubtitle || undefined}>
      <AgentMascot
        size={96}
        decorative
        visual={{ action, label: title }}
        playback={{ scope, enabled: action === 'preparing' }}
      />
      <h1>{title}</h1>
      {subtitle === undefined ? null : <p>{subtitle}</p>}
    </header>
  );
}

export function Progress({
  client,
  id,
  owner,
  entry,
  onNavigate,
}: {
  readonly client: PublicClient;
  readonly id: string;
  readonly owner?: string;
  readonly entry?: { readonly publicId: string; readonly preview: TriggerPreview };
  readonly onNavigate: AppRouter['navigate'];
}) {
  const read = useBootstrapRead();
  const progress = useRecordedProgress(client, id);
  const record = progress.record;
  const [preview, setPreview] = useState<TriggerPreview>();
  const [copyStatus, setCopyStatus] = useState<string>();
  const tone = record === undefined ? 'active' : summaryTone(record);
  const title =
    progress.error === undefined ? heading(record, tone) : publicCopy.progressUnavailable;
  const action = progress.error === undefined ? mascotActions[tone] : 'rest';
  const header = (
    <PreparationHeading
      title={title}
      action={action}
      reserveSubtitle={tone === 'active'}
      subtitle={action === 'preparing' && record !== undefined ? publicCopy.automatic : undefined}
    />
  );
  useEffect(() => {
    document.title = publicCopy.pageTitle(title);
  }, [title]);
  const publicId = record?.public_id;
  const description = entry?.publicId === publicId ? entry?.preview : undefined;
  const draft = record?.state === 'draft';
  const blocked = record?.blocked_reason;
  const agentId =
    record?.resolution.agent.state === 'pending' ? undefined : record?.resolution.agent.id;
  useLayoutEffect(() => {
    if ((record?.state === 'ready' || record?.state === 'completed') && agentId !== undefined)
      onNavigate({ kind: 'agent', agentId }, { replace: true });
  }, [record?.state, agentId, onNavigate]);
  useEffect(() => {
    if (publicId === undefined || !draft) return;
    const request = read((signal) => client.requests.preview(publicId, { signal }));
    void request.result.then(
      (value) => {
        if (!request.cancelled) setPreview(value);
      },
      () => undefined,
    );
    return request.cancel;
  }, [client, publicId, draft, read]);
  const back = (value: Launch) =>
    onNavigate({
      kind: 'public_trigger',
      publicId: value.public_id,
      placementId: value.placement_id,
    });
  const startOver = (value: Launch) => {
    const route = {
      kind: 'public_trigger' as const,
      publicId: value.public_id,
      placementId: value.placement_id,
    };
    try {
      createIntent(route, 'new');
      onNavigate(route);
    } catch {
      setCopyStatus(publicCopy.storageUnavailable);
    }
  };
  if (record === undefined)
    return (
      <section className={styles.preparation}>
        {header}
        {progress.error === undefined ? (
          <SkeletonRows label={publicCopy.loading} />
        ) : (
          <Alert
            tone="error"
            actions={
              <Button variant="outline" size="sm" onClick={progress.refresh}>
                {publicCopy.retry}
              </Button>
            }
          >
            {progress.error}
          </Alert>
        )}
      </section>
    );
  const summary = blocked === undefined ? requestStates[record.state] : blockedStates[blocked.type];
  const connectionTarget: ConnectionTarget = { type: 'launch', id: record.id };
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(record.id);
      setCopyStatus(publicCopy.copied);
    } catch {
      setCopyStatus(publicCopy.copyFailed);
    }
  };
  return (
    <section className={`public-progress ${styles.preparation} ${styles.progress}`}>
      {header}
      {blocked?.type === 'connection_required' ? (
        <ConnectionWizard
          presentation="dialog"
          target={connectionTarget}
          onReady={progress.refresh}
          onCancel={() => back(record)}
        />
      ) : null}
      <Presence>
        {record.failure === undefined ? null : (
          <div className={`public-alert ${styles.alertRow}`}>
            <Alert
              placement={progressStyles.alertPlacement}
              tone="error"
              actions={
                <>
                  {agentId === undefined ? null : (
                    <Button
                      variant="primary"
                      onClick={() => onNavigate({ kind: 'agent', agentId })}
                    >
                      {publicCopy.continue}
                    </Button>
                  )}
                  <Button variant="outline" size="sm" onClick={progress.refresh}>
                    {publicCopy.checkAgain}
                  </Button>
                  <Button variant="outline" size="sm" onClick={() => startOver(record)}>
                    {publicCopy.startOver}
                  </Button>
                  <Button
                    variant="outline"
                    size="sm"
                    icon={<IconCopyOutline16 />}
                    onClick={() => void copy()}
                  >
                    {publicCopy.copySupport}
                  </Button>
                </>
              }
            >
              {failureRemediation(record.failure.code)}
            </Alert>
            <Presence>
              {copyStatus === undefined ? null : (
                <AsyncStatus as="p" live="polite">
                  {copyStatus}
                </AsyncStatus>
              )}
            </Presence>
          </div>
        )}
      </Presence>
      {record.state === 'cancelled' ? (
        <>
          <p>{publicCopy.cancelled}</p>
          <Button
            variant="outline"
            placement={styles.restartPlacement}
            onClick={() => startOver(record)}
          >
            {publicCopy.startOver}
          </Button>
        </>
      ) : null}
      <LaunchProgress record={record} />
      <Badge tone={tone} live>
        {summary}
      </Badge>
      {progress.observedAt === undefined ? null : (
        <p className={`public-observed ${styles.observed}`}>
          {progress.error === undefined
            ? publicCopy.observation(new Date(progress.observedAt).toLocaleTimeString())
            : publicCopy.offline(new Date(progress.observedAt).toLocaleTimeString())}
        </p>
      )}
      <Presence>
        {progress.error === undefined ? null : (
          <div className={`public-alert ${styles.updateNotice}`}>
            <Alert
              placement={progressStyles.alertPlacement}
              tone="warning"
              actions={
                <Button variant="outline" onClick={progress.refresh}>
                  {publicCopy.checkAgain}
                </Button>
              }
            >
              {progress.error}
            </Alert>
          </div>
        )}
      </Presence>
      <Presence>
        {draft ? (
          <ReviewCard
            key={record.trust.confirmation_digest ?? record.id}
            client={client}
            record={record}
            expectedSubject={owner}
            preview={preview}
            onChanged={progress.changed}
            onClose={() => back(record)}
          />
        ) : null}
      </Presence>
      {!draft && description !== undefined ? (
        <section className={styles.context} aria-label={description.title}>
          <h2>{description.title}</h2>
          <p className={styles.publisher}>{publicCopy.from(description.publisher_display_name)}</p>
          {description.description ? <p>{description.description}</p> : null}
          {description.what_happens.length > 0 ? (
            <WhatHappensNext sentences={description.what_happens} />
          ) : null}
          <Details preview={description} />
        </section>
      ) : null}
    </section>
  );
}

const mascotActions = {
  active: 'preparing',
  neutral: 'ready',
  warning: 'question',
  muted: 'rest',
  error: 'failed',
} as const satisfies Record<StatusTone, AgentVisualAction>;

function heading(record: Launch | undefined, tone: StatusTone): string {
  if (record === undefined) return publicCopy.title;
  if (tone === 'error') return publicCopy.failed;
  if (tone === 'warning')
    return record.state === 'draft' ? publicCopy.review : publicCopy.attention;
  if (tone === 'muted')
    return record.state === 'cancelled' ? publicCopy.cancelledTitle : publicCopy.paused;
  if (tone === 'neutral') return publicCopy.ready;
  if (record.resolution.agent.state === 'reused') return publicCopy.resuming;
  if (record.blocked_reason?.type === 'sandbox_paused_reviving') return publicCopy.waking;
  return publicCopy.title;
}

const stateTones = {
  draft: 'warning',
  resolving: 'active',
  sandbox_pending: 'active',
  workspace_pending: 'active',
  agent_pending: 'active',
  message_pending: 'active',
  ready: 'neutral',
  completed: 'neutral',
  failed_retryable: 'error',
  failed_terminal: 'error',
  cancelled: 'muted',
} as const satisfies Record<Launch['state'], StatusTone>;

const blockedTones = {
  connection_required: 'warning',
  orchestration_paused: 'muted',
  sandbox_paused_reviving: 'active',
  recovery_required: 'warning',
} as const satisfies Record<NonNullable<Launch['blocked_reason']>['type'], StatusTone>;

/** The overall state's tone, from the same record its word comes from. */
function summaryTone(record: Launch): StatusTone {
  const blocked = record.blocked_reason;
  return blocked === undefined ? stateTones[record.state] : blockedTones[blocked.type];
}
