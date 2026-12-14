import { useCallback, useContext, useId, useRef, useState } from 'react';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { SandboxFundingNotice } from './SandboxFundingNotice';
import { FundingReturn } from './FundingReturn';
import { AsyncStatus } from '../ui/AsyncStatus';
import type { UsageClient } from './client';
import { Modal } from '../ui/Modal';
import { focusTarget } from '../ui/focus';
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
  const [returned, setReturned] = useState(false);
  if (!open && returned) setReturned(false);
  const consume = useCallback(() => {
    setReturned(true);
    consumeBillingReturn?.();
  }, [consumeBillingReturn]);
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
          requested={open && billingReturn && funding.enabled}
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
            returned={returned}
            returning={billingReturn}
          />
        </section>
      )}
    </Modal>
  );
}
