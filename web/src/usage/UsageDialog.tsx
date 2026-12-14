import { useCallback, useContext, useId, useRef, useState } from 'react';
import type { SandboxStanding } from '@cma/client';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { SandboxFundingNotice } from './SandboxFundingNotice';
import { FundingReturn } from './FundingReturn';
import { AsyncStatus } from '../ui/AsyncStatus';
import type { UsageClient } from './client';
import { Modal } from '../ui/Modal';
import { focusTarget } from '../ui/focus';
import { buttonClassName } from '../ui/Button';
import { routePath } from '../routing/routes';
import { MetricsDashboard } from './metrics/MetricsDashboard';
import { useMeasuredUsage } from '../data/usage';
import { useUsageSelection } from '../state/usageSelection';
import { UsageAgentPicker } from './UsageAgentPicker';
import { AccountLimits } from './AccountLimits';
import { anonymousReportOwner, type UsageReportOwner } from './metrics/reportOwner';

export function UsageDialog({
  client,
  open,
  onClose,
  principal = anonymousReportOwner,
  appearanceNotice = false,
  billingReturn = false,
  consumeBillingReturn,
}: {
  readonly client?: UsageClient;
  readonly open: boolean;
  readonly onClose: () => void;
  readonly principal?: UsageReportOwner;
  readonly appearanceNotice?: boolean;
  readonly billingReturn?: boolean;
  readonly consumeBillingReturn?: () => void;
}) {
  const funding = useContext(SandboxFundingContext);
  const billingHeading = useRef<HTMLHeadingElement>(null);
  const billingHeadingId = useId();
  const billingVisible = open && funding?.enabled === true;
  const [returned, setReturned] = useState<SandboxStanding>();
  if (!billingVisible && returned) setReturned(undefined);
  const consume = useCallback(
    (standing: SandboxStanding | undefined) => {
      setReturned(standing);
      consumeBillingReturn?.();
    },
    [consumeBillingReturn],
  );
  const currentStanding = funding?.standing;
  const returnedEligible =
    !billingReturn &&
    returned !== undefined &&
    returned.funding_state !== 'restricted' &&
    currentStanding?.funding_state === returned.funding_state &&
    currentStanding.account_ref === returned.account_ref &&
    currentStanding.standing_revision === returned.standing_revision &&
    currentStanding.owner_ref.subject === returned.owner_ref.subject;
  const measured = useMeasuredUsage(client?.readMeasuredUsage, open);
  const [selection, onSelection] = useUsageSelection(false, principal.principal);
  return (
    <Modal
      keepMounted
      open={open}
      title="Your usage"
      onClose={onClose}
      placement="usage-dialog"
      recoverFocusOnContentChange={billingVisible}
    >
      {funding && (
        <FundingReturn
          requested={open && billingReturn && funding.hasCurrentLease}
          consume={consume}
          recheck={funding.recheck}
        />
      )}
      {billingVisible && (
        <a
          href={`#${billingHeadingId}`}
          data-initial-focus="true"
          onClick={(event) => {
            event.preventDefault();
            focusTarget(billingHeading.current);
          }}
        >
          Billing managed by NyxID
        </a>
      )}
      {client?.accountQuotas ? (
        <AccountLimits key={principal.cacheKey} api={client.accountQuotas} active={open} />
      ) : (
        <p className="usage-section-description">Usage only, not a bill</p>
      )}
      {appearanceNotice && (
        <AsyncStatus as="p" live="polite">
          Appearance is now in your account menu.
        </AsyncStatus>
      )}
      {client ? (
        <MetricsDashboard
          api={client.usageMetrics}
          history={client.usage}
          admin={false}
          principal={principal}
          measured={measured}
          active={open}
          selection={selection}
          onSelection={onSelection}
          agentPicker={(draft, update, authorized, reportScope) => (
            <UsageAgentPicker
              client={client}
              sandbox={draft.sandbox}
              value={draft.agent}
              active={open}
              authorized={authorized}
              reportScope={reportScope}
              onChange={(agent) => update({ ...draft, agent })}
            />
          )}
        />
      ) : (
        <AsyncStatus as="p" live="polite">
          Usage reporting is unavailable. Try again when the service is connected.
        </AsyncStatus>
      )}
      {billingVisible && (
        <section aria-labelledby={billingHeadingId}>
          <h3 id={billingHeadingId} ref={billingHeading} tabIndex={-1}>
            Billing
          </h3>
          <SandboxFundingNotice
            usage
            funding={funding}
            returned={!billingReturn && returned?.funding_state === 'restricted'}
            returning={billingReturn && funding.hasCurrentLease}
          />
          {returnedEligible && (
            <div>
              <AsyncStatus as="p" live="polite">
                Billing status updated. Open your Sandboxes to resume when you’re ready.
              </AsyncStatus>
              <a
                className={buttonClassName('outline', 'sm')}
                href={routePath({ kind: 'agent_manager', view: 'sandboxes' })}
              >
                Open your Sandboxes
              </a>
            </div>
          )}
        </section>
      )}
    </Modal>
  );
}
