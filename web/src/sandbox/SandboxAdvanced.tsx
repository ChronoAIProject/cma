import { Presence } from '../ui/Presence';
import { useEffect, useId, useRef, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import type { SandboxDetail, SandboxEvent, WorkspaceDetail } from '../api/types';
import { Modal } from '../ui/Modal';
import { Button } from '../ui/Button';
import { readSandboxHistory } from './eventHistory';
import { SandboxReadStatus } from './SandboxReadStatus';
import { SandboxRuntimeFacts } from './SandboxRuntimeFacts';
import { eventLabel } from '../vocabulary/status';
import { ProvisioningProgress } from './ProvisioningProgress';
import { sandboxProgress, workspaceProgress } from './progress';
import { sandboxCurrentOperationResult } from './parkedRuntimeUpdate';

export function SandboxAdvanced({
  client,
  sandbox,
  onClose,
  getReturnFocus,
}: {
  readonly client: CmaWebClient;
  readonly sandbox: SandboxDetail;
  readonly onClose: () => void;
  readonly getReturnFocus?: () => HTMLElement | null;
}) {
  const [events, setEvents] = useState<readonly SandboxEvent[]>();
  const history = useRef<readonly SandboxEvent[]>([]);
  const [workspaces, setWorkspaces] = useState<readonly WorkspaceDetail[]>([]);
  const [error, setError] = useState<string>();
  const [retry, setRetry] = useState(0);
  const [retrying, setRetrying] = useState(false);
  const eventsHeading = useId();
  useEffect(() => {
    const abort = new AbortController();
    void readSandboxHistory(client, sandbox.id, abort.signal, history.current)
      .then((value) => {
        if (!abort.signal.aborted) {
          history.current = value;
          setEvents(value);
          setError(undefined);
          setRetrying(false);
        }
      })
      .catch((cause: unknown) => {
        if (!abort.signal.aborted) {
          setError(cause instanceof Error ? cause.message : 'Events unavailable.');
          setRetrying(false);
        }
      });
    void Promise.all(
      sandbox.workspaces.map((workspace) =>
        client.readWorkspace(workspace.id, { signal: abort.signal }),
      ),
    )
      .then((value) => {
        if (!abort.signal.aborted)
          setWorkspaces(value.filter((workspace) => workspace.sandboxId === sandbox.id));
      })
      .catch(() => {});
    return () => abort.abort();
  }, [client, sandbox, retry]);
  const operation = sandbox.lifecycle?.operation;
  const startedAt = sandboxCurrentOperationResult(sandbox.lifecycle)?.startedAt;
  const eventStatus =
    error !== undefined
      ? undefined
      : retrying || events === undefined
        ? 'Loading events'
        : events.length === 0
          ? 'No events'
          : `${events.length} ${events.length === 1 ? 'event' : 'events'} loaded.`;
  return (
    <Modal
      open
      title="Technical details"
      onClose={onClose}
      getReturnFocus={getReturnFocus}
      placement="modal--wide"
      recoverFocusOnContentChange
    >
      <div className="sandbox-advanced">
        <dl>
          <div>
            <dt>Workspace limit</dt>
            <dd>{sandbox.limits.maxWorkspaces}</dd>
          </div>
          <div>
            <dt>Agents per workspace</dt>
            <dd>{sandbox.limits.maxAgentsPerWorkspace}</dd>
          </div>
          <div>
            <dt>Persistent storage</dt>
            <dd>
              {sandbox.status === 'retired'
                ? 'This environment is retired. Retained runtime details do not indicate that its storage is still available.'
                : sandbox.status === 'retiring'
                  ? 'Storage cleanup is part of environment retirement. Retained details describe the previous runtime.'
                  : 'Agent Sandbox persists this Sandbox on its attached PV. CMA does not create, schedule, download or delete S3 snapshots.'}
            </dd>
          </div>
        </dl>
        <SandboxRuntimeFacts
          sandboxId={sandbox.id}
          runtimeVersion={sandbox.runtimeVersion}
          update={sandbox.runtimeUpdate}
          copyable
        />
        {operation === undefined ? null : (
          <p>
            Current operation: {operation.opKind.replaceAll('_', ' ')} (
            {operation.phase.replaceAll('_', ' ')}).
            {startedAt ? (
              <>
                {' '}
                Started <time dateTime={startedAt}>{new Date(startedAt).toLocaleString()}</time>.
              </>
            ) : null}
          </p>
        )}
        {events !== undefined && ['provisioning', 'failed'].includes(sandbox.status) ? (
          <ProvisioningProgress
            title="Sandbox preparation"
            steps={sandboxProgress(sandbox, events)}
            failure={sandbox.failure}
          />
        ) : null}
        {workspaces.map((workspace) => (
          <section className="sandbox-page__band" key={workspace.id}>
            <h3>{workspace.name}</h3>
            <p>
              <code>{workspace.path}</code>
            </p>
            {events !== undefined && ['preparing', 'failed'].includes(workspace.status) ? (
              <ProvisioningProgress
                title={`${workspace.name} preparation`}
                steps={workspaceProgress(workspace, events)}
                failure={workspace.failure}
              />
            ) : null}
          </section>
        ))}
        <section className="sandbox-page__band" aria-labelledby={eventsHeading}>
          <h3 id={eventsHeading}>Events</h3>
          <Presence>
            {error !== undefined ? (
              <div role="alert">
                <p>{error}</p>
                <Button
                  onClick={() => {
                    setError(undefined);
                    setRetrying(true);
                    setRetry((value) => value + 1);
                  }}
                >
                  Try again
                </Button>
              </div>
            ) : null}
          </Presence>
          <SandboxReadStatus message={eventStatus} visuallyHidden={!retrying && !!events?.length} />
          {events !== undefined && events.length > 0 ? (
            <ol className="sandbox-page__events">
              {events.map((event) => (
                <li key={event.seq}>
                  <span>{eventLabel(event.kind.type)}</span>
                  <time dateTime={event.appendedAt}>
                    {new Date(event.appendedAt).toLocaleString()}
                  </time>
                </li>
              ))}
            </ol>
          ) : null}
        </section>
      </div>
    </Modal>
  );
}
