import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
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
  if (!funding) return null;
  const { standing, previous, checking, unavailable, recheck } = funding;
  const state = standing?.funding_state;
  const restricted = state === 'restricted';
  const pending =
    funding.visible &&
    (returning ||
      (checking &&
        (previous?.funding_state === 'restricted' || previous?.funding_state === 'grace')));
  if (!pending && !unavailable && !restricted && state !== 'grace') {
    return usage && state === 'normal' ? (
      <p className="usage-section-description">Usage and billing are managed by NyxID</p>
    ) : null;
  }
  const checkout = fundingCheckoutLink((standing ?? previous)?.top_up_url);
  const title = pending
    ? 'Checking billing status…'
    : unavailable
      ? 'Billing status is temporarily unavailable'
      : state === 'grace'
        ? 'Your balance is slightly negative. Your Sandbox is still available. Top up in NyxID to avoid a pause.'
        : usage
          ? 'Your account is restricted.'
          : paused
            ? 'Your Sandbox is paused. Top up, then select Resume.'
            : 'Safely pausing your Sandbox. Your files will be preserved';
  return (
    <Alert
      live={false}
      tone={pending || unavailable ? 'info' : 'warning'}
      title={
        <AsyncStatus as="span" live="polite">
          {title}
        </AsyncStatus>
      }
      actions={
        <>
          {checkout && (
            <a className="button button--outline button--sm" href={checkout}>
              Top up in NyxID
            </a>
          )}
          {(state !== 'grace' || pending) && (
            <Button
              variant="outline"
              size="sm"
              aria-disabled={checking}
              onClick={() => {
                if (!checking) void recheck();
              }}
            >
              {unavailable ? 'Retry billing check' : 'Recheck billing status'}
            </Button>
          )}
        </>
      }
    >
      {restricted && !pending && (
        <>
          {returned && (
            <p>Your account is still restricted; check the payment and available funds in NyxID.</p>
          )}
          <p>
            Compute charges stop after pause. Retained disk continues to be billed until you delete
            the Sandbox.
          </p>
          <p>
            Conversation history and exported Deliverables can be downloaded now. Workspace files
            are preserved and become available after a top-up and manual Resume.
          </p>
        </>
      )}
    </Alert>
  );
}
