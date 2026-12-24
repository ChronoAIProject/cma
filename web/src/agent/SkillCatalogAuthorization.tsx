import { useRef, type ReactNode } from 'react';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import type { CatalogFailure } from '../profiles/catalogFailure';
import { signInPath } from '../auth/nyxid';
import {
  navigateToServiceAuthorization,
  startServiceAuthorization,
} from '../auth/serviceAuthorization';
import { useCommand } from '../data/command';
import { routePath } from '../routing/routes';
import { beginSignIn } from '../state/signIn';
import { ActionButton } from '../ui/actions/ActionButton';
import { useAsyncAction } from '../ui/actions/useAsyncAction';

interface AuthorizationProps {
  readonly agentId: string;
  readonly owner: string;
}

export function SkillCatalogAuthorization(props: AuthorizationProps) {
  return <AuthorizationAction key={JSON.stringify([props.owner, props.agentId])} {...props} />;
}

function AuthorizationAction({ agentId, owner }: AuthorizationProps) {
  const returnTo = routePath({ kind: 'agent', agentId });
  const { run } = useCommand({
    send: (_input: undefined, { signal }) =>
      startServiceAuthorization(
        { type: 'agent', id: agentId },
        owner,
        returnTo,
        signal,
        'skill_catalog',
      ),
  });
  const redirected = useRef(false);
  const pendingLabel = 'Opening authorization…';
  const failure = 'Ornn authorization could not start.';
  const action = useAsyncAction({
    availability: { allowed: true },
    pendingLabel,
    unknownMessage: failure,
    reportUnexpectedError,
    async execute() {
      if (redirected.current) return { kind: 'succeeded', message: pendingLabel };
      try {
        const destination = await run(undefined);
        navigateToServiceAuthorization(window, destination);
        redirected.current = true;
        return { kind: 'succeeded', message: pendingLabel };
      } catch (error) {
        if (!(error instanceof DOMException && error.name === 'AbortError'))
          reportUnexpectedError(error);
        return { kind: 'rejected', message: failure };
      }
    },
  });

  const outcome = action.state.phase === 'settled' ? action.state.outcome : undefined;
  const navigating = outcome?.kind === 'succeeded';
  return (
    <>
      {outcome?.kind === 'rejected' ? (
        <p>
          {failure} Try again or{' '}
          <a href={signInPath(returnTo)} onClick={() => beginSignIn()}>
            sign in again
          </a>
          .
        </p>
      ) : null}
      <ActionButton variant="primary" action={{ ...action, canRun: action.canRun && !navigating }}>
        {action.busy || navigating ? pendingLabel : 'Authorize Ornn access'}
      </ActionButton>
    </>
  );
}

function reportUnexpectedError(error: unknown) {
  console.warn('Could not start Agent skill catalogue authorization.', {
    reason: error instanceof Error ? error.name : 'unknown',
  });
}

export function SkillCatalogFailure({
  failure,
  showDiagnostics,
  waiting,
  children,
}: {
  readonly failure: CatalogFailure;
  readonly showDiagnostics: boolean;
  readonly waiting: boolean;
  readonly children: ReactNode;
}) {
  const guidance = showDiagnostics
    ? failure.message
    : failure.kind === 'service_authorization'
      ? 'Connect the skills catalogue to continue.'
      : 'The skills catalogue is unavailable.';
  return (
    <Alert
      tone="error"
      title={
        <span role="heading" aria-level={3}>
          Couldn’t load the skills catalog
        </span>
      }
      actions={children}
    >
      <p>{guidance}</p>
      {showDiagnostics && (
        <>
          {failure.status !== undefined && <p>HTTP status: {failure.status}</p>}
          {failure.code !== undefined && <p>Code: {failure.code}</p>}
          {failure.requestId !== undefined && <p>Request ID: {failure.requestId}</p>}
        </>
      )}
      {waiting && (
        <AsyncStatus as="p" live="polite">
          Waiting before another catalog request is allowed.
        </AsyncStatus>
      )}
    </Alert>
  );
}
