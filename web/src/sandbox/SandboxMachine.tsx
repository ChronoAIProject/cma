import pageStyles from './SandboxPage.module.css';
import { useState, type ReactNode } from 'react';
import type { SandboxDetail, SandboxProfileSettings } from '../api/types';
import { Alert } from '../ui/Alert';
import styles from './SandboxBand.module.css';
import { Button } from '../ui/Button';
import { codexProviderName } from '../profiles/modelProvider';
import { Resources } from '../agent/Resources';
import {
  environmentName,
  environmentSandboxRelease,
  missingWorkspaceDetails,
} from './environmentDisplay';
import { Section } from '../ui/Section';
import { environmentActivityLabel, sandboxProgressCopy } from '../vocabulary/sandboxProgress';
import { sandboxCurrentOperationResult } from '../vocabulary/parkedRuntimeUpdate';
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
  const workspaceHasAgent = contents?.workspaces.some(({ agents }) =>
    agents.some(({ status }) => status !== 'deleted'),
  );
  const awaitingAgent =
    !resourceAgent &&
    !contents?.failed &&
    (contents === undefined ||
      workspaceHasAgent ||
      missingWorkspaceDetails(sandbox, contents.workspaces).length > 0);
  const workspaces = sandbox.workspaces.filter((workspace) => workspace.status !== 'removed');
  const operation = sandbox.lifecycle?.operation;
  const startedAt = sandboxCurrentOperationResult(sandbox.lifecycle)?.startedAt;
  return (
    <div className={pageStyles.detailStack}>
      {directories}
      <Section title="Resources & runtime">
        {visible ? (
          <Resources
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
                      notice: 'Resume the Sandbox to see current usage.',
                    }
                  : sandbox.status === 'active' && awaitingAgent
                    ? { state: 'checking', notice: 'Getting usage data…' }
                    : {
                        state: 'unavailable',
                        notice:
                          sandbox.status === 'retired'
                            ? 'This environment is no longer running. Live resource usage is no longer available.'
                            : sandbox.status === 'retiring'
                              ? 'Live usage is unavailable while this environment is being deleted.'
                              : resourceAgent === undefined
                                ? contents?.failed
                                  ? 'Workspace details could not be loaded.'
                                  : 'Resources are available when this Sandbox has an Agent.'
                                : sandbox.status === 'active' && !sandbox.runtimeVersion
                                  ? ''
                                  : 'Current usage will be available when the Sandbox is running.',
                      }
            }
            release={environmentSandboxRelease(sandbox)}
          />
        ) : null}
      </Section>
      {runtime}
      <details className={pageStyles['sandbox-runtime-details']}>
        <summary>Machine details</summary>
        <dl>
          <div>
            <dt>Owner</dt>
            <dd>{environmentName(sandbox.ownerName, sandbox.owner ?? '', 'Name unavailable')}</dd>
          </div>
          <div>
            <dt>Model access</dt>
            <dd>
              {settings === undefined
                ? settingsLoaded
                  ? 'Unavailable'
                  : '—'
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
        {onAlwaysOnChange === undefined ? null : (
          <div>
            <h3>Always on</h3>
            <p>
              {sandbox.alwaysOn === true
                ? 'An administrator approved Always on, so automatic pause skips this Sandbox.'
                : 'Always on is off. Only an administrator can approve an exception.'}
            </p>
            {sandbox.alwaysOn === true ? (
              <Button
                variant="outline"
                size="sm"
                disabled={alwaysOnBusy || busy || stale}
                onClick={() => {
                  setAlwaysOnBusy(true);
                  setAlwaysOnError(undefined);
                  void onAlwaysOnChange(false)
                    .catch(() => setAlwaysOnError('Could not turn off Always on.'))
                    .finally(() => setAlwaysOnBusy(false));
                }}
              >
                Turn off Always on
              </Button>
            ) : null}
            {alwaysOnError === undefined ? null : <p role="alert">{alwaysOnError}</p>}
          </div>
        )}
      </details>
    </div>
  );
}
