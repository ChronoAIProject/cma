import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useState, type ReactNode } from 'react';
import { isServiceDenial, useServiceSession } from '../data/services/adapter';
import { evaluateAccessGate, type AccessObservation } from '../auth/accessGate';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { DocumentTitleScope, useDocumentTitle } from '../ui/useDocumentTitle';
import { beginSignIn } from '../state/signIn';
import type { Denied, Service, ServiceSession } from './client';
export function ServicePage({
  service,
  children,
  renderStatus,
  viewer,
  authority,
}: {
  readonly service: Service;
  readonly children: (session: ServiceSession, denied: Denied, notice?: ReactNode) => ReactNode;
  readonly renderStatus?: (content: ReactNode) => ReactNode;
  /**
   * Who the shell is signed in as, when that is known. A change re-checks the
   * service session, and the page is withheld until the session is confirmed
   * for the new viewer: another tab signing in as someone else must never show
   * them the work this page retained, even while the service cannot answer.
   */
  readonly viewer?: string;
  readonly authority?: string;
}) {
  const scope = JSON.stringify([viewer, authority]);
  const [state, setState] = useState<{
    scope: string;
    session?: ServiceSession;
    error?: string;
    anonymous?: boolean;
    forbidden?: boolean;
    /** The viewer and capability scope the session was last confirmed for. */
    confirmedFor?: string;
    /** The scope a refusal answered. */
    refusedFor?: string;
  }>({ scope });
  if (state.scope !== scope) {
    setState({ scope, session: state.session, confirmedFor: state.confirmedFor });
  }
  const [revision, setRevision] = useState(0);
  const name = 'Event Gateway';
  const signedOutOfGateway = state.anonymous === true && state.refusedFor === scope;
  const observed = useServiceSession(service, viewer, scope, revision, signedOutOfGateway);
  // A callback from the previous account can outlive its request.
  const denied = useCallback<Denied>(
    (status) => {
      setState((current) => {
        if (current.scope !== scope || (current.anonymous && current.refusedFor === scope))
          return current;
        return status === 403
          ? { scope, forbidden: true, refusedFor: scope }
          : { scope, anonymous: true, refusedFor: scope };
      });
    },
    [scope],
  );
  const [lastObservation, setLastObservation] = useState<{
    data: ServiceSession | undefined;
    error: unknown;
    errorUpdatedAt: number;
  }>();
  if (
    lastObservation?.data !== observed.data ||
    lastObservation?.error !== observed.error ||
    lastObservation?.errorUpdatedAt !== observed.errorUpdatedAt
  ) {
    setLastObservation(observed);
    if (!refusedFor(state, scope)) {
      if (isServiceDenial(observed.error)) {
        denied(observed.error.status);
      } else if (observed.error) {
        setState({
          ...state,
          error: 'Event Gateway could not be checked. Try again.',
        });
      } else if (observed.data) {
        setState({ scope, session: observed.data, confirmedFor: scope });
      }
    }
  }
  let observation: AccessObservation = { kind: 'pending' };
  if (state.refusedFor === scope && state.anonymous) observation = { kind: 'refused', status: 401 };
  if (state.refusedFor === scope && state.forbidden) observation = { kind: 'refused', status: 403 };
  if (!refusedFor(state, scope)) {
    if (observed.ready && state.confirmedFor === scope) observation = { kind: 'granted' };
    else if (state.error) observation = { kind: 'failed' };
  }
  const gate = evaluateAccessGate({ account: observation });
  const withheld = !gate.canRead;
  useDocumentTitle(name, withheld ? 'task' : 'inherit');
  const notice = state.error ? (
    <Alert
      tone="error"
      actions={
        <Button
          variant="outline"
          size="sm"
          onClick={() => {
            setState((current) => ({ ...current, error: undefined }));
            setRevision((value) => value + 1);
          }}
        >
          Try again
        </Button>
      }
    >
      {state.error}
    </Alert>
  ) : undefined;
  const status = (
    <>
      {notice}
      {gate.state === 'sign_in_required' ? (
        <section className="service-panel">
          <p>Sign in with NyxID to open {name}.</p>
          <a
            className="service-link"
            href="/auth/login?return_to=%2Fevent-gateway"
            onClick={() => beginSignIn()}
          >
            Sign in with NyxID
          </a>
        </section>
      ) : gate.state === 'forbidden' ? (
        // The alert is the whole answer; a panel around it would draw a second edge.
        <section className="service-forbidden">
          <Alert
            tone="warning"
            title={`Your account doesn't have ${name} permissions.`}
            actions={
              <Button
                variant="outline"
                size="sm"
                onClick={() => {
                  setState({ scope });
                  setRevision((value) => value + 1);
                }}
              >
                Check again
              </Button>
            }
          />
        </section>
      ) : state.error ? null : (
        <AsyncStatus kind="loading" message={`Opening ${name}…`} />
      )}
    </>
  );
  const statusView = renderStatus ? (
    renderStatus(status)
  ) : (
    <main className="service-page">{status}</main>
  );
  if (state.session && !refused(state)) {
    const content = children(state.session, denied, notice);
    // The session's page stays mounted while it is withheld, so work that does
    // belong to the confirmed viewer is still there when it is shown again.
    return (
      <>
        {withheld ? statusView : null}
        <div className="service-page__session" hidden={withheld} inert={withheld || undefined}>
          <DocumentTitleScope
            key={JSON.stringify([state.session.subject, [...state.session.permissions].sort()])}
            visible={!withheld}
          >
            {renderStatus ? (
              content
            ) : (
              <main className="service-page">
                {notice}
                {content}
              </main>
            )}
          </DocumentTitleScope>
        </div>
      </>
    );
  }
  return statusView;
}

/** A refusal outlives an earlier session check that is still in flight. */
function refused(state: { readonly anonymous?: boolean; readonly forbidden?: boolean }) {
  return state.anonymous === true || state.forbidden === true;
}

/** A refusal outlives a session check for the viewer it answered. */
function refusedFor(
  state: {
    readonly anonymous?: boolean;
    readonly forbidden?: boolean;
    readonly refusedFor?: string;
  },
  scope: string,
) {
  return refused(state) && state.refusedFor === scope;
}
