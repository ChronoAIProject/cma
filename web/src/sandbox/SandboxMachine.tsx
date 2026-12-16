import { useState, type ReactNode } from 'react';
import type { SandboxDetail, SandboxProfileSettings } from '../api/types';
import { Alert } from '../ui/Alert';
import styles from './SandboxBand.module.css';
import { Button } from '../ui/Button';
import { codexProviderName } from '../profiles/modelProvider';
import { Resources } from '../agent/Resources';
import { REQUIRED_AGENT_SCOPES } from '../agent/requiredScopes';
import { SandboxRuntimeFacts } from './SandboxRuntimeFacts';
import { SandboxServiceReach } from './SandboxAccess';
import { environmentActivityLabel, sandboxProgressCopy } from '../vocabulary/sandboxProgress';
import { sandboxCurrentOperationResult } from './parkedRuntimeUpdate';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { sandboxCheckpointCaptureHeld } from './lifecycle';

export function SandboxMachine({
  sandbox,
  contents,
  settings,
  settingsLoaded,
  onRetry,
  runtime,
  visible,
  directories,
  busy,
  stale = false,
  onAlwaysOnChange,
}: {
  readonly sandbox: SandboxDetail;
  readonly contents?: SandboxContents;
  readonly settings?: SandboxProfileSettings;
  readonly settingsLoaded: boolean;
  readonly onRetry: () => void;
  /** The owner's Runtime card, when the public update projection is available. */
  readonly runtime?: ReactNode;
  readonly visible: boolean;
  readonly directories: ReactNode;
  readonly busy: boolean;
  readonly stale?: boolean;
  readonly onAlwaysOnChange?: (alwaysOn: boolean) => Promise<void>;
}) {
  const [alwaysOnBusy, setAlwaysOnBusy] = useState(false);
  const [alwaysOnError, setAlwaysOnError] = useState<string>();
  const resourceAgent = contents?.agents.find((agent) => agent.status !== 'deleted');
  const workspaces = sandbox.workspaces.filter((workspace) => workspace.status !== 'removed');
  const operation = sandbox.lifecycle?.operation;
  const startedAt = sandboxCurrentOperationResult(sandbox.lifecycle)?.startedAt;
  return (
    <>
      {directories}
      {onAlwaysOnChange === undefined ? null : (
        <section className="sandbox-page__band">
          <h2>Sandbox controls</h2>
          <div className="sandbox-page__toolbar">
            <h3>Always on</h3>
            {sandbox.alwaysOn === true ? (
              <Button
                variant="outline"
                size="sm"
                disabled={alwaysOnBusy || busy || stale}
                onClick={() => {
                  setAlwaysOnBusy(true);
                  setAlwaysOnError(undefined);
                  void onAlwaysOnChange(false)
                    .catch((error: unknown) => {
                      setAlwaysOnError(
                        error instanceof Error ? error.message : 'Could not turn off Always on.',
                      );
                    })
                    .finally(() => setAlwaysOnBusy(false));
                }}
              >
                Turn off Always on
              </Button>
            ) : null}
          </div>
          <p className="sandbox-page__hint">
            {sandbox.alwaysOn === true
              ? 'An administrator approved Always on, so automatic pause skips this Sandbox.'
              : 'Always on is off. Only an administrator can approve an exception.'}
          </p>
          {alwaysOnError === undefined ? null : <p role="alert">{alwaysOnError}</p>}
        </section>
      )}
      <section className="sandbox-page__band">
        <h2>Machine resources</h2>
        {visible ? (
          <Resources
            layout="tiles"
            agentId={resourceAgent?.id}
            sandboxId={sandbox.id}
            availability={
              sandbox.status === 'active' &&
              resourceAgent &&
              sandbox.runtimeVersion &&
              !busy &&
              !stale &&
              sandbox.lifecycle !== undefined &&
              !sandboxCheckpointCaptureHeld(sandbox) &&
              !sandbox.lifecycle.operation
                ? { state: 'live', runtimeVersion: sandbox.runtimeVersion }
                : sandbox.status === 'paused'
                  ? {
                      state: 'paused',
                      notice: 'Sandbox paused. Live resources resume when it is active.',
                    }
                  : {
                      state: 'unavailable',
                      notice:
                        sandbox.status === 'retired'
                          ? 'This environment is no longer running. Live resource usage is no longer available.'
                          : sandbox.status === 'retiring'
                            ? 'Live resource usage is unavailable while this environment is retiring.'
                            : resourceAgent === undefined
                              ? 'Resources are available when this Sandbox has an Agent.'
                              : 'Live resources will be available when the Sandbox is active.',
                    }
            }
            extraReading={
              <div className="resources__row">
                <span className="resources__figure">
                  Runtime ·{' '}
                  {(sandbox.runtimeUpdate === undefined
                    ? sandbox.runtimeVersion
                    : sandbox.runtimeUpdate.currentVersion) ?? 'Not reported'}
                </span>
              </div>
            }
          />
        ) : null}
        {runtime ?? (
          <SandboxRuntimeFacts
            sandboxId={sandbox.id}
            runtimeVersion={sandbox.runtimeVersion}
            update={sandbox.runtimeUpdate}
            copyable
          />
        )}
      </section>
      <section className="sandbox-page__band">
        <h2>Machine details</h2>
        <dl>
          <div>
            <dt>Owner</dt>
            <dd>{sandbox.ownerName?.trim() || 'Name unavailable'}</dd>
          </div>
          <div>
            <dt>Model access</dt>
            <dd>
              {settings === undefined
                ? settingsLoaded
                  ? 'Unavailable'
                  : 'Loading'
                : codexProviderName(settings.modelAccess)}
            </dd>
          </div>
          <div>
            <dt>Workspace limit</dt>
            <dd>
              {workspaces.length} of {sandbox.limits.maxWorkspaces}
            </dd>
          </div>
          <div>
            <dt>Tasks per workspace</dt>
            <dd>Up to {sandbox.limits.maxAgentsPerWorkspace}</dd>
          </div>
          <div>
            <dt>Saved files</dt>
            <dd>
              {sandbox.status === 'retired'
                ? 'This environment has been deleted. Its machine details are kept for reference.'
                : sandbox.status === 'retiring'
                  ? 'Deletion is in progress. These are the last reported machine details.'
                  : sandboxProgressCopy.savedHome}
            </dd>
          </div>
          {operation === undefined ? null : (
            <div>
              <dt>Current activity</dt>
              <dd>
                {environmentActivityLabel(sandbox)}
                {startedAt && Number.isFinite(Date.parse(startedAt)) ? (
                  <>
                    {' '}
                    · Started{' '}
                    <time dateTime={startedAt}>{new Date(startedAt).toLocaleString()}</time>
                  </>
                ) : null}
              </dd>
            </div>
          )}
        </dl>
        {settingsLoaded && settings === undefined ? (
          <Alert
            placement={styles.alertPlacement}
            tone="warning"
            live={false}
            actions={
              <Button variant="outline" size="sm" onClick={onRetry}>
                Try again
              </Button>
            }
          >
            Agent access settings could not be loaded.
          </Alert>
        ) : null}
      </section>
      <section className="sandbox-page__band">
        <h2>Agent key</h2>
        <p>Managed by NyxID</p>
        <p>Required services</p>
        <ul>
          {REQUIRED_AGENT_SCOPES.map((service) => (
            <li key={service}>{service}</li>
          ))}
        </ul>
        <SandboxServiceReach sandbox={sandbox} contents={contents} settings={settings} />
      </section>
    </>
  );
}
