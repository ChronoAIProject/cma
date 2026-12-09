import { AsyncStatus } from '../../ui/AsyncStatus';
import { type EnvironmentFeature } from '@cma/client';
import type { useAgentAccess } from '../../resources/agentAccess';
import { Alert } from '../../ui/Alert';
import { Button } from '../../ui/Button';
import { ComputerToolsHelp } from './ComputerToolsHelp';

import { useAgentEnvironment } from '../../data/agentEnvironment';
export { useAgentEnvironment };

export function EnvironmentAvailability({
  environment: { state, reload },
  subject,
}: {
  readonly subject: 'file' | 'screen' | 'operation';
  readonly environment: ReturnType<typeof useAgentEnvironment>;
}) {
  const pending =
    subject === 'file' ? 'Checking file access…' : `Checking ${subject} availability…`;
  const unavailable =
    subject === 'file'
      ? 'File access is unavailable.'
      : `${subject === 'screen' ? 'Screen' : 'Operation output'} is unavailable.`;
  return (
    <>
      <AsyncStatus
        kind={state.status === 'loading' ? 'loading' : 'empty'}
        message={
          state.status === 'ready'
            ? `${subject === 'file' ? 'File' : subject === 'screen' ? 'Screen' : 'Operation'} availability was not reported.`
            : state.status === 'loading'
              ? pending
              : state.transient
                ? `We couldn’t check ${subject} availability.`
                : unavailable
        }
      />
      {state.status === 'error' ? (
        <Button size="sm" onClick={reload}>
          Try again
        </Button>
      ) : null}
    </>
  );
}

export function FileAvailability({
  shared,
  access,
  environment,
  reported,
  onReturnToConversation,
}: {
  readonly onReturnToConversation?: () => void;
  readonly shared: boolean;
  readonly access: ReturnType<typeof useAgentAccess>;
  readonly environment: ReturnType<typeof useAgentEnvironment>;
  readonly reported: boolean;
}) {
  if (
    shared &&
    (access.state.status !== 'ready' ||
      !access.state.value.access?.capabilities.includes('view_files'))
  )
    return (
      <>
        <AsyncStatus
          kind={access.state.status === 'loading' ? 'loading' : 'empty'}
          message={
            access.state.status === 'loading'
              ? 'Checking file access…'
              : access.state.status === 'error'
                ? 'We couldn’t check file access.'
                : 'You do not have access to these files.'
          }
        />
        <Button size="sm" onClick={access.reload}>
          Check access again
        </Button>
      </>
    );
  if (reported && environment.state.status !== 'ready')
    return <EnvironmentAvailability subject="file" environment={environment} />;
  const feature = environment.state.status === 'ready' ? environment.state.value?.files : undefined;
  if (feature && feature.state !== 'available')
    return (
      <FeatureAvailability
        name="Files"
        feature={feature}
        onRetry={environment.reload}
        onReturnToConversation={onReturnToConversation}
      />
    );
  return <AsyncStatus kind="empty" message="File access is unavailable for this Agent." />;
}

function hasScreenAvailabilityRetry(feature: EnvironmentFeature): boolean {
  return (
    feature.state === 'temporarily_unavailable' &&
    feature.reason !== 'browser_paused' &&
    feature.reason !== 'browser_disconnected'
  );
}

export function showScreenReconnect(feature?: EnvironmentFeature): boolean {
  if (!feature) return true;
  return (
    feature.state === 'available' ||
    (feature.state === 'temporarily_unavailable' && !hasScreenAvailabilityRetry(feature))
  );
}

export function FeatureAvailability({
  name,
  feature,
  onRetry,
  policyDisabled = false,
  onReturnToConversation,
}: {
  readonly policyDisabled?: boolean;
  readonly onReturnToConversation?: () => void;
  readonly onRetry?: () => void;
  readonly name: string;
  readonly feature: EnvironmentFeature;
}) {
  if (name === 'Browser' && feature.reason === 'browser_paused')
    return (
      <>
        <AsyncStatus
          kind="empty"
          message="No live screen is available right now. You can continue reading this conversation."
        />
        {onRetry ? (
          <Button size="sm" onClick={onRetry}>
            Check again
          </Button>
        ) : null}
      </>
    );
  if (name === 'Browser' && feature.reason === 'browser_disconnected')
    return <AsyncStatus kind="empty" message="Browser disconnected." />;
  if (name === 'Browser' && hasScreenAvailabilityRetry(feature))
    return (
      <div className="agent-computer__guidance">
        <Alert
          tone="info"
          title="Live screen is temporarily unavailable."
          actions={
            onRetry && (
              <Button size="sm" variant="primary" onClick={onRetry}>
                Try again
              </Button>
            )
          }
        />
      </div>
    );
  if (feature.state === 'not_enabled' && (name === 'Browser' || name === 'Files'))
    return (
      <div className="agent-computer__guidance">
        <AsyncStatus
          kind="empty"
          message={
            name === 'Browser'
              ? 'Live screen is not enabled'
              : 'File browsing is not available for this environment.'
          }
        />
        {name === 'Browser' && policyDisabled ? (
          <p>
            This service does not currently allow you to enable a live screen for this environment.
          </p>
        ) : null}
        {onReturnToConversation ? <p>You can continue the conversation</p> : null}
        <div className="agent-computer__guidance-actions">
          {onReturnToConversation ? (
            <Button size="sm" variant="primary" onClick={onReturnToConversation}>
              Back to conversation
            </Button>
          ) : null}
          <ComputerToolsHelp />
        </div>
      </div>
    );
  const fileDescription = {
    available: 'File browsing is available.',
    unsupported: 'This environment does not support file browsing.',
    not_enabled: 'File browsing is not enabled for this environment.',
    forbidden: 'You do not have access to these files.',
    temporarily_unavailable: 'We couldn’t check file availability.',
  }[feature.state];
  const display = name === 'Browser' ? 'Live screen' : name;
  const description = {
    available: `${display} is available but cannot be displayed here.`,
    unsupported: `${display} is not supported by this environment.`,
    not_enabled: `${display} is not enabled for this environment.`,
    forbidden: `${display} access is not permitted.`,
    temporarily_unavailable: `${display} is temporarily unavailable.`,
  }[feature.state];
  return (
    <>
      <AsyncStatus kind="empty" message={name === 'Files' ? fileDescription : description} />
      {onRetry && ['temporarily_unavailable', 'forbidden'].includes(feature.state) ? (
        <Button size="sm" onClick={onRetry}>
          Try again
        </Button>
      ) : null}
    </>
  );
}
