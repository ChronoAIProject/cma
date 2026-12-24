import { useCallback, useContext, useId, useRef, useState } from 'react';
import type { SandboxStanding } from '@cma/client';
import { matchesEligibleStanding, SandboxFundingContext } from '../data/sandboxStanding';
import { SandboxFundingNotice } from '../funding/SandboxFundingNotice';
import { FundingReturn } from '../funding/FundingReturn';
import { AsyncStatus } from '../ui/AsyncStatus';
import type { UsageClient } from '../api/usage';
import { Modal } from '../ui/Modal';
import { focusTarget } from '../ui/focus';
import { Button } from '../ui/Button';
import { MetricsDashboard } from './metrics/MetricsDashboard';
import { useMeasuredUsage } from '../data/usage/reads';
import { useUsageSelection } from './useUsageSelection';
import { UsageAgentPicker } from './UsageAgentPicker';
import { AccountLimits } from './AccountLimits';
import { anonymousReportOwner, type UsageReportOwner } from '../data/usage/reportOwner';

export function UsageDialog({
  client,
  open,
  onClose,
  principal = anonymousReportOwner,
  appearanceNotice = false,
  billingReturn = false,
  consumeBillingReturn,
  openPersonalSandboxes,
}: {
  readonly client?: UsageClient;
  readonly open: boolean;
  readonly onClose: () => void;
  readonly principal?: UsageReportOwner;
  readonly appearanceNotice?: boolean;
  readonly billingReturn?: boolean;
  readonly consumeBillingReturn?: () => void;
  readonly openPersonalSandboxes?: (standing: SandboxStanding) => void;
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
  const currentStanding = funding?.hasCurrentLease
    ? (funding.standing ?? funding.previous)
    : undefined;
  const returnedEligible =
    !billingReturn && returned !== undefined && matchesEligibleStanding(returned, currentStanding);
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
        <Button
          variant="outline"
          size="sm"
          data-initial-focus="true"
          onClick={() => focusTarget(billingHeading.current)}
        >
          Billing managed by NyxID
        </Button>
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
          {returnedEligible && openPersonalSandboxes && (
            <div>
              <AsyncStatus as="p" live="polite">
                Billing status updated. Open your Sandboxes to resume when you’re ready.
              </AsyncStatus>
              <Button variant="outline" size="sm" onClick={() => openPersonalSandboxes(returned)}>
                Open your Sandboxes
              </Button>
            </div>
          )}
        </section>
      )}
    </Modal>
  );
}
