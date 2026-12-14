import { useState } from 'react';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button, buttonClassName } from '../ui/Button';
import type { SandboxFunding } from '../data/sandboxStanding';
import { fundingCheckoutLink } from './FundingReturn';

export function SandboxFundingNotice({
  funding,
  usage = false,
  paused = false,
  returned = false,
  returning = false,
}: {
  readonly funding?: SandboxFunding;
  readonly usage?: boolean;
  readonly paused?: boolean;
  readonly returned?: boolean;
  readonly returning?: boolean;
}) {
  const [rechecking, setRechecking] = useState(false);
  if (!funding?.enabled) return null;
  const { standing, previous, checking, unavailable, recheck } = funding;
  const current = standing ?? previous;
  const state = current?.funding_state;
  const restricted = state === 'restricted';
  const explicitCheck = returning || rechecking;
  const pending = checking || explicitCheck;
  const showUnavailable = unavailable && !explicitCheck;
  if (!explicitCheck && !showUnavailable && !restricted && state !== 'grace') {
    return usage && state === 'normal' ? (
      <p className="usage-section-description">Usage and billing are managed by NyxID</p>
    ) : null;
  }
  const checkout = pending || unavailable ? undefined : fundingCheckoutLink(standing?.top_up_url);
  const title = showUnavailable
    ? 'Billing status is temporarily unavailable'
    : restricted
      ? paused
        ? 'Your Sandbox is paused.'
        : 'Your account is restricted.'
      : state === 'grace'
        ? 'Your balance is slightly negative. Your Sandbox is still available.'
        : undefined;

  const refresh = async () => {
    if (pending) return;
    setRechecking(true);
    try {
      await recheck();
    } finally {
      setRechecking(false);
    }
  };

  return (
    <Alert
      live={false}
      tone={showUnavailable || title === undefined ? 'info' : 'warning'}
      title={
        title === undefined ? undefined : (
          <AsyncStatus as="span" live="polite">
            {title}
          </AsyncStatus>
        )
      }
      actions={
        <>
          {checkout && (
            <a className={buttonClassName('outline', 'sm')} href={checkout}>
              Top up in NyxID
            </a>
          )}
          {(state !== 'grace' || showUnavailable) && (
            <Button
              variant="outline"
              size="sm"
              aria-disabled={pending}
              onClick={() => void refresh()}
            >
              {showUnavailable ? 'Retry billing check' : 'Recheck billing status'}
            </Button>
          )}
        </>
      }
    >
      {explicitCheck && (
        <AsyncStatus as="p" live="polite">
          Checking billing status…
        </AsyncStatus>
      )}
      {explicitCheck && !showUnavailable && (restricted || state === 'grace') && (
        <p>Last confirmed billing status.</p>
      )}
      {restricted && !showUnavailable && (
        <>
          {returned && (
            <p>Your account is still restricted; check the payment and available funds in NyxID.</p>
          )}
          {paused && <p>Once billing is eligible, select Resume.</p>}
          {(usage || paused) && (
            <>
              <p>
                Compute charges stop after pause. Retained disk continues to be billed until you
                delete the Sandbox.
              </p>
              <p>
                Conversation history and exported Deliverables can be downloaded now. Workspace
                files are preserved and become available once billing is eligible and you resume.
              </p>
            </>
          )}
        </>
      )}
    </Alert>
  );
}
