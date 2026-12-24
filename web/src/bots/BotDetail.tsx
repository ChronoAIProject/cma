import { useCommand } from '../data/command';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useContext, useRef, useState } from 'react';
import { PageHeader } from '../ui/PageHeader';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import type { Bot } from '@cma/client';
import { routePath, type AppRoute } from '../routing/routes';
import { Alert } from '../ui/Alert';
import { Badge } from '../ui/Badge';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import { RiskConfirmation } from '../ui/RiskConfirmation';
import { ReadView } from '../ui/ReadView';
import { BotStatus, BotTestResult } from './BotStatus';
import { definiteRefusal, problem, stateLabels, stateTones, type BotClient } from './model';
import { QueryIdentity } from '../data/queryIdentity';
import { botDetail, botList } from '../data/bots/reads';
import { useRead } from '../data/read/useRead';
import { useReadCache } from '../data/read/useReadCache';

type Action = 'test' | 'disable' | 'enable' | 'rotateKeys' | 'delete';
export function BotDetail({
  client,
  id,
  onNavigate,
}: {
  readonly client: BotClient;
  readonly id: string;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const [failure, setFailure] = useState<string>();
  const [confirm, setConfirm] = useState<'delete' | 'rotateKeys'>();
  const [uncertain, setUncertain] = useState<{ action: Action; before: Bot }>();
  const [deletionAttempted, setDeletionAttempted] = useState(false);
  const submitting = useRef(false);
  const authority = useContext(QueryIdentity);
  const reads = useReadCache();
  const consumer = useRead(botDetail, id);
  const deleted = deletionAttempted && consumer.state === 'refused' && consumer.status === 404;
  const bot = consumer.state === 'ready' ? consumer.value : undefined;
  const fresh = consumer.state === 'ready' && consumer.fresh;
  useDocumentTitle(bot?.name ?? 'Consumer');
  const settled =
    bot !== undefined &&
    bot.operation === null &&
    ['active', 'disabled', 'failed'].includes(bot.state);
  const confirmed =
    fresh &&
    bot !== undefined &&
    uncertain !== undefined &&
    ((uncertain.action === 'disable' && bot.state === 'disabled') ||
      (uncertain.action === 'enable' && bot.state === 'active') ||
      (uncertain.action === 'rotateKeys' &&
        (bot.channel?.version ?? 0) > (uncertain.before.channel?.version ?? 0)) ||
      (uncertain.action === 'test' &&
        bot.last_test !== null &&
        bot.last_test.tested_at !== uncertain.before.last_test?.tested_at));
  const unconfirmed = uncertain !== undefined && !confirmed;
  const command = useCommand({
    send: async ({ action, before }: { action: Action; before: Bot }, { signal }) => {
      const options = { signal };
      const result =
        action === 'test'
          ? { ...before, last_test: await client.bots.test(id, options) }
          : await client.bots[action](id, options);
      signal.throwIfAborted();
      reads.accept(botDetail, id, result);
      reads.refresh(botList);
    },
  });
  const busy = command.isPending;
  const available = fresh && settled && !busy && !unconfirmed;
  const run = async (action: Action) => {
    if (!authority.canRead() || submitting.current || !available || bot === undefined) return;
    submitting.current = true;
    setFailure(undefined);
    setUncertain({ action, before: bot });
    if (action === 'delete') setDeletionAttempted(true);
    try {
      await command.run({ action, before: bot });
      if (!authority.canRead()) return;
      setUncertain(undefined);
      setConfirm(undefined);
    } catch (error) {
      if (!authority.canRead() || (error instanceof DOMException && error.name === 'AbortError'))
        return;
      setFailure(problem(error));
      if (definiteRefusal(error)) {
        setUncertain(undefined);
        if (action === 'delete') setDeletionAttempted(false);
      }
    } finally {
      submitting.current = false;
    }
  };
  return (
    <section aria-labelledby="bot-detail-title">
      <div className="bots__header">
        <PageHeader
          breadcrumb={[
            { label: 'Event Gateway' },
            {
              label: 'Consumers',
              href: routePath({ kind: 'bots' }),
              onSelect: () => onNavigate({ kind: 'bots' }),
            },
            { label: bot?.name ?? 'Consumer' },
          ]}
          title={bot?.name ?? 'Consumer'}
          headingId="bot-detail-title"
          badge={
            bot === undefined ? undefined : (
              <Badge tone={stateTones[bot.state]} live>
                {stateLabels[bot.state]}
              </Badge>
            )
          }
          actions={
            <Button
              variant="outline"
              size="sm"
              icon={<IconRefreshOutline16 />}
              aria-label="Refresh status"
              onClick={() => void consumer.refresh()}
            >
              Refresh
            </Button>
          }
        />
      </div>
      <div className="bots__body">
        {deleted ? (
          <AsyncStatus as="p" live="polite">
            Consumer deleted. Its channel and Agent access have been removed.
          </AsyncStatus>
        ) : (
          <ReadView reading={consumer} what="consumer">
            {(bot) => (
              <>
                <BotStatus bot={bot} />
                <dl className="bots__facts">
                  <dt>Provider</dt>
                  <dd>{bot.provider === 'cma_codex' ? 'CMA' : bot.provider}</dd>
                  <dt>Provider level</dt>
                  <dd>{bot.channel?.level ?? 'Not reported'}</dd>
                  <dt>Sandbox profile</dt>
                  <dd>
                    {bot.sandbox_profile
                      ? `${bot.sandbox_profile.id} · Version ${bot.sandbox_profile.revision}`
                      : 'Not reported'}
                  </dd>
                  <dt>Workspace profile</dt>
                  <dd>
                    {bot.workspace_profile
                      ? `${bot.workspace_profile.id} · Version ${bot.workspace_profile.revision}`
                      : 'Not reported'}
                  </dd>
                  <dt>Access expiry</dt>
                  <dd>
                    {bot.credentials_expire_at === null
                      ? 'Not reported'
                      : new Date(bot.credentials_expire_at).toLocaleString()}
                  </dd>
                </dl>
                {bot.connection_ref ? (
                  <section className="bots__section">
                    <div className="bots__section-header">
                      <h2>Event Gateway connection</h2>
                      <Button
                        variant="outline"
                        size="sm"
                        onClick={() => onNavigate({ kind: 'event_gateway' })}
                      >
                        Open Event Gateway
                      </Button>
                    </div>
                    <p>The Gateway manages the channel connection and message delivery.</p>
                  </section>
                ) : bot.channel === null ? null : (
                  <div>
                    <h2>Callback URL</h2>
                    <code className="bots__callback">{bot.channel.callback_url}</code>
                  </div>
                )}
                <h2>Last test</h2>
                <BotTestResult result={bot.last_test} />
                <div className="bots__actions">
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={!available || bot.state !== 'active'}
                    onClick={() => void run('test')}
                  >
                    Run synthetic test
                  </Button>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={!available || !['active', 'disabled'].includes(bot.state)}
                    onClick={() => void run(bot.state === 'disabled' ? 'enable' : 'disable')}
                  >
                    {bot.state === 'disabled' ? 'Enable consumer' : 'Disable consumer'}
                  </Button>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={!available || !['active', 'disabled'].includes(bot.state)}
                    onClick={() => setConfirm('rotateKeys')}
                  >
                    Rotate keys
                  </Button>
                  <Button
                    variant="danger"
                    size="sm"
                    disabled={!available}
                    onClick={() => setConfirm('delete')}
                  >
                    Delete consumer
                  </Button>
                </div>
                {bot.operation === null ? null : (
                  <p>Actions become available when the current operation finishes.</p>
                )}
                {fresh ? null : <p>Current status must be checked before another action.</p>}
                {!busy ? null : (
                  <AsyncStatus as="p" live="polite">
                    Waiting for CMA to accept the request.
                  </AsyncStatus>
                )}
                {failure === undefined ? null : <Alert tone="error">{failure}</Alert>}
                {!unconfirmed || busy ? null : (
                  <AsyncStatus as="p" live="polite">
                    The {uncertain.action === 'rotateKeys' ? 'key rotation' : uncertain.action}{' '}
                    outcome is unconfirmed. Refresh status to inspect recorded progress. This page
                    will not repeat the request automatically.
                  </AsyncStatus>
                )}
                {confirm !== 'rotateKeys' ? null : (
                  <div className="bots__confirm">
                    <p>
                      Replace this Bot’s access keys. CMA updates its connection before revoking the
                      old keys.
                    </p>
                    <div className="bots__actions">
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={busy}
                        onClick={() => setConfirm(undefined)}
                      >
                        Cancel rotation
                      </Button>
                      <Button
                        variant="primary"
                        size="sm"
                        disabled={!available}
                        onClick={() => void run('rotateKeys')}
                      >
                        Confirm key rotation
                      </Button>
                    </div>
                  </div>
                )}
                <RiskConfirmation
                  open={confirm === 'delete'}
                  title={`Delete ${bot.name}`}
                  description="This removes the Bot’s connection, routes and access. It stops receiving new channel messages. Existing CMA conversations remain retained."
                  acknowledgeLabel="I understand this Bot connection will be removed."
                  confirmLabel="Confirm deletion"
                  busy={busy}
                  confirmDisabled={!available}
                  onCancel={() => setConfirm(undefined)}
                  onConfirm={() => void run('delete')}
                  failure={failure}
                />
              </>
            )}
          </ReadView>
        )}
      </div>
    </section>
  );
}
