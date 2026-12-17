import { useState } from 'react';
import { useReviewConfirmation } from '../../data/agentDetails/reviewConfirmation';
import { AsyncStatus } from '../../ui/AsyncStatus';
import type { AgentFilesClient } from '../../api/agentFiles';
import type { AgentEnvironment } from '@cma/client';
import { Button } from '../../ui/Button';

type Plan = NonNullable<AgentEnvironment['recovery']>;
export type PrepareComputerReview = (text: string, permitted: () => boolean) => boolean;

const TEMPLATE = [
  'I agree to use my own browser for this task.',
  'Source: my own browser (manual review)',
  'URL visited:',
  'Observations for each requested check:',
  'Checks I could not complete:',
].join('\n');

function allowsManualReview(plan: Plan) {
  return (
    plan.subject_scope === 'owner' &&
    (plan.access_revalidate_at === null || Date.parse(plan.access_revalidate_at) > Date.now()) &&
    plan.actions.some((action) => action.kind === 'manual_review')
  );
}

export function ComputerRecoveryActions({
  plan,
  browserMounted,
  controlAvailable,
  files,
  refreshing,
  onCheckAgain,
  onPrepare,
  onReturn,
}: {
  readonly plan: Plan;
  readonly browserMounted: boolean;
  readonly controlAvailable: boolean;
  readonly files?: AgentFilesClient;
  readonly refreshing: boolean;
  readonly onCheckAgain: () => void;
  readonly onPrepare?: PrepareComputerReview;
  readonly onReturn?: () => void;
}) {
  const [choosing, setChoosing] = useState(false);
  const [checked, setChecked] = useState(false);
  const [notice, setNotice] = useState<'draft' | 'unconfirmed'>();
  const allowed = allowsManualReview(plan) && !!onPrepare && !!onReturn && !!files?.environment;
  const { preparing, cancel, run } = useReviewConfirmation(
    plan.agent_id,
    plan.binding,
    files,
    allowed,
  );

  function prepare() {
    if (!allowed || !onPrepare || preparing) return;
    setNotice(undefined);
    void run(
      (response, signal) => {
        const current = response.recovery;
        const permitted = () =>
          !signal.aborted &&
          response.agent_id === plan.agent_id &&
          current?.binding === plan.binding &&
          allowsManualReview(current);
        if (!permitted()) setNotice('unconfirmed');
        else if (onPrepare(TEMPLATE, permitted)) onReturn?.();
        else setNotice('draft');
      },
      () => setNotice('unconfirmed'),
    );
  }

  const canRecheck =
    plan.actions.some((action) => action.kind === 'recheck') ||
    (plan.screen === 'agent_browser' && (!browserMounted || !controlAvailable));
  if (browserMounted && controlAvailable) return null;
  return (
    <section className="computer-recovery-panel" aria-label="Browser recovery">
      <AsyncStatus
        kind="empty"
        message={
          !browserMounted
            ? checked && !refreshing
              ? 'The latest check could not confirm an available CMA Screen.'
              : 'CMA Screen availability has not been confirmed.'
            : 'Browser control is currently unavailable.'
        }
      />
      <div className="computer-recovery-panel__actions">
        {canRecheck && (
          <Button
            size="sm"
            disabled={refreshing || preparing}
            onClick={() => {
              setChecked(true);
              onCheckAgain();
            }}
          >
            Check again
          </Button>
        )}
        {allowed && !choosing && (
          <Button size="sm" onClick={() => setChoosing(true)}>
            Use my own browser
          </Button>
        )}
        {onReturn && (
          <Button size="sm" onClick={onReturn}>
            Return to conversation
          </Button>
        )}
      </div>
      {canRecheck && <p>Checking reads the current state. It may still be unavailable.</p>}
      {choosing && allowed && (
        <>
          <p>
            Review the page using your own device and browser sign-in. The CMA Browser session stays
            separate. Only perform the requested checks, then send your actual observations in this
            conversation.
          </p>
          <div className="computer-recovery-panel__actions">
            <Button size="sm" disabled={preparing || refreshing} onClick={() => void prepare()}>
              Agree and prepare results
            </Button>
            <Button
              size="sm"
              onClick={() => {
                cancel();
                setNotice(undefined);
                setChoosing(false);
              }}
            >
              Keep waiting for CMA browser
            </Button>
          </div>
          {notice === 'draft' && (
            <div>
              <AsyncStatus
                kind="refresh"
                message="The draft could not be prepared. Copy this template into the original conversation."
              />
              <pre>{TEMPLATE}</pre>
            </div>
          )}
          {notice === 'unconfirmed' && (
            <AsyncStatus kind="refresh" message="Sending access could not be confirmed." />
          )}
        </>
      )}
    </section>
  );
}
