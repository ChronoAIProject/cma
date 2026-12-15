import { useResourceMutations } from '../data/resourceMutations';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useRef, useState } from 'react';
import type { ShareReceipt, ResourceShare } from '@cma/client';
import type { ResourceViewsClient } from './client';
import type { CommandKeys } from '../api/client';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import { Picker } from '../ui/Picker';
import { useResourceOrganizations, useResourceShares } from '../data/resourceAccess';
import {
  matchesShare,
  sharingDeadline,
  shareExposure,
  shareModes,
  type ShareTarget,
} from './sharing';
import { useShareChangeRecovery } from './useShareChangeRecovery';
import { RevocationStatus } from './RevocationStatus';
import { UnresolvedRevocations } from './UnresolvedRevocations';
import { ShareRow } from './ShareRow';

export type ShareCommand = {
  readonly key: string;
  readonly expected: {
    readonly organization: string;
    readonly mode: ResourceShare['mode'];
    readonly id?: string;
    readonly revision: number;
    readonly revoked: boolean;
  };
  readonly send: (signal: AbortSignal, idempotencyKey: string) => Promise<ShareReceipt>;
};

export function ShareScopeEditor({
  client,
  target,
  keys,
  ownerId,
}: {
  readonly client: ResourceViewsClient;
  readonly target: ShareTarget;
  readonly keys: CommandKeys;
  readonly ownerId?: string;
}) {
  const { kind, id } = target;
  const sharing = useResourceShares(client, kind, id);
  const organizations = useResourceOrganizations(client);
  const choices = organizations.state.status === 'ready' ? organizations.state.value : [];
  const shares = sharing.state.status === 'ready' ? sharing.state.value : undefined;
  const [organization, setOrganization] = useState('');
  const [mode, setMode] = useState<ResourceShare['mode']>('view');
  const [acknowledged, setAcknowledged] = useState(false);
  const { operation, start } = useResourceMutations();
  const busy = operation !== undefined;
  const [failure, setFailure] = useState<string>();
  const [notice, setNotice] = useState<string>();
  const active = useRef<{ cancel: () => void } | undefined>(undefined);
  const name = (org: string) =>
    choices.find((choice) => choice.id === org)?.display_name?.trim() ||
    'Organization name unavailable';
  const available = shares !== undefined;
  const recovery = useShareChangeRecovery(client, target, ownerId, available, sharing.reload);
  const changing = busy || recovery.busy;
  useEffect(() => {
    if (!available) active.current?.cancel();
  }, [available]);
  useEffect(() => () => active.current?.cancel(), [client, kind, id]);
  const run = async (command: ShareCommand) => {
    if (active.current !== undefined || recovery.busy || !available) return;
    if (ownerId && command.expected.id) {
      await recovery.send({
        key: keys.for(`${kind}:${id}:${command.key}`),
        shareId: command.expected.id,
        revision: command.expected.revision - 1,
        organization: command.expected.organization,
        mode: command.expected.mode,
        revoked: command.expected.revoked,
      });
      return;
    }
    const request = start('change', async (signal) => {
      const started = Date.now();
      const access = await client.resourceAccess.effective(kind, id, { signal });
      sharingDeadline(access, started);
      signal.throwIfAborted();
      return command.send(signal, keys.for(`${kind}:${id}:${command.key}`));
    });
    active.current = request;
    setFailure(undefined);
    setNotice(undefined);
    const timer = setTimeout(() => {
      request.cancel();
      if (active.current === request) {
        setFailure(
          'The result could not be confirmed. Retry the same action to recover its result.',
        );
        active.current = undefined;
      }
    }, 15_000);
    try {
      const receipt = await request.result;
      request.signal.throwIfAborted();
      const expected = command.expected;
      if (
        !matchesShare(receipt.share, target) ||
        receipt.share.target_org_id !== expected.organization ||
        receipt.share.mode !== expected.mode ||
        (expected.id !== undefined && receipt.share.id !== expected.id) ||
        receipt.share.revision !== expected.revision ||
        (receipt.share.revoked_at !== null) !== expected.revoked
      )
        throw new Error(
          'Sharing response did not confirm the requested change. Check current sharing before retrying.',
        );
      keys.settle(`${kind}:${id}:${command.key}`);
      setNotice('Sharing command confirmed. Current grants are shown below.');
      setAcknowledged(false);
      sharing.reload();
    } catch (error) {
      if (!request.signal.aborted) {
        setFailure(
          error instanceof Error
            ? error.message
            : 'Sharing could not be updated. Retry the same action.',
        );
        sharing.reload();
      }
    } finally {
      clearTimeout(timer);
      if (active.current === request) {
        active.current = undefined;
      }
    }
  };
  const selected = choices.find((choice) => choice.id === organization);
  const existing = shares?.some((share) => share.target_org_id === organization);
  return (
    <div className="resource-sharing">
      <div className="resource-sharing__header">
        <h3>Whole Sandbox · {target.name}</h3>
        <Button
          variant="outline"
          size="sm"
          icon={<IconRefreshOutline16 />}
          aria-label="Refresh sharing"
          disabled={changing}
          onClick={() => {
            sharing.reload();
            organizations.reload();
          }}
        >
          Refresh
        </Button>
      </div>
      <p>This scope includes every current and future Workspace and Agent in the Sandbox.</p>
      {failure === undefined ? null : <p role="alert">{failure}</p>}
      {notice === undefined ? null : (
        <AsyncStatus as="p" live="polite">
          {notice}
        </AsyncStatus>
      )}
      {sharing.state.status === 'loading' ? (
        <AsyncStatus as="p" live="polite">
          Checking current sharing access
        </AsyncStatus>
      ) : null}
      {sharing.state.status === 'error' ? <p role="alert">{sharing.state.message}</p> : null}
      {recovery.error ? <p role="alert">{recovery.error}</p> : null}
      {recovery.notice ? (
        <AsyncStatus as="p" live="polite">
          {recovery.notice}
        </AsyncStatus>
      ) : null}
      {available ? (
        <UnresolvedRevocations client={client} owner={ownerId} kind={kind} id={id} />
      ) : null}
      {available
        ? recovery.changes.map((change) => (
            <div key={change.key} aria-label="Saved share change">
              <p>
                {change.revoked
                  ? 'Revoke access'
                  : `Change access to ${shareModes.find((item) => item.value === change.mode)?.label ?? change.mode}`}{' '}
                · {name(change.organization)}
              </p>
              {change.operation ? (
                <RevocationStatus
                  client={client}
                  owner={ownerId}
                  target={target}
                  intent={change}
                  expected={change}
                  onEffective={recovery.complete}
                />
              ) : (
                <Alert
                  tone="warning"
                  live={false}
                  actions={
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={changing}
                      onClick={() => void recovery.send(change)}
                    >
                      Retry saved share change
                    </Button>
                  }
                >
                  The result is unconfirmed. Retry the saved request to recover its outcome.
                </Alert>
              )}
            </div>
          ))
        : null}
      {shares === undefined ? null : (
        <>
          <h3>Current grants</h3>
          {shares.length === 0 ? (
            <p>No direct organization grants.</p>
          ) : (
            <ul className="resource-sharing__grants">
              {shares.map((share) => (
                <ShareRow
                  key={`${share.id}:${share.revision}`}
                  share={share}
                  name={name(share.target_org_id)}
                  target={target}
                  client={client}
                  busy={changing || recovery.changes.some((row) => row.shareId === share.id)}
                  onCommand={run}
                />
              ))}
            </ul>
          )}
          <h3>Share with an organization</h3>
          {organizations.state.status === 'loading' ? (
            <AsyncStatus as="p" live="polite">
              Loading organization choices
            </AsyncStatus>
          ) : null}
          {organizations.state.status === 'error' ? (
            <p role="alert">
              Organization choices are unavailable. Existing grants can still be revoked.
            </p>
          ) : null}
          {organizations.state.status === 'ready' && choices.length === 0 ? (
            <p>No current organizations are available for a new share.</p>
          ) : null}
          <Picker
            label="Share with organization"
            value={organization}
            options={[
              {
                value: '',
                label: 'Choose organization',
                unavailable: 'Select a current organization.',
              },
              ...choices.map((choice) => ({
                value: choice.id,
                label: choice.display_name?.trim() || 'Organization name unavailable',
              })),
            ]}
            disabled={changing || choices.length === 0}
            onChange={(value) => {
              setOrganization(value);
              setAcknowledged(false);
            }}
          />
          <Picker
            label="New share access"
            value={mode}
            options={shareModes}
            disabled={changing}
            onChange={(value) => {
              setMode(value);
              setAcknowledged(false);
            }}
          />
          <div className="resource-sharing__preview" aria-label="Sharing exposure preview">
            <p>{shareExposure(mode)}</p>
          </div>
          <label className="resource-sharing__acknowledgement">
            <input
              type="checkbox"
              checked={acknowledged}
              disabled={changing}
              onChange={(event) => setAcknowledged(event.target.checked)}
            />
            I intend to share the whole Sandbox, including its current and future resources.
          </label>
          {existing ? (
            <p>
              This organization already has a direct grant. Use its controls above to change access.
            </p>
          ) : null}
          <Button
            variant="primary"
            disabled={changing || selected === undefined || existing || !acknowledged}
            onClick={() =>
              void run({
                key: `create:${organization}:${mode}`,
                expected: { organization, mode, revision: 1, revoked: false },
                send: (signal, idempotencyKey) =>
                  client.resourceAccess.createShare(
                    kind,
                    id,
                    { target_org_id: organization, mode },
                    { signal, idempotencyKey },
                  ),
              })
            }
          >
            Create share
          </Button>
        </>
      )}
    </div>
  );
}
