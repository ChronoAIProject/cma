import { useEffect } from 'react';
import { billingReturnPath, classifyReturnTarget } from '../auth/returnTarget';
import type { SandboxStanding } from '@cma/client';
import type { SandboxFunding } from '../data/sandboxStanding';

const checkoutPath = '/billing/top-up';

export function fundingCheckoutLink(
  value: string | undefined,
  origin = window.location.origin,
  trustedOrigin: string | undefined = import.meta.env.VITE_CMA_NYXID_CHECKOUT_ORIGIN,
) {
  if (!value || !trustedOrigin || !URL.canParse(value) || !URL.canParse(trustedOrigin)) return;
  const trusted = new URL(trustedOrigin);
  const candidate = new URL(value);
  const returnTo = origin + billingReturnPath;
  const fields = [...candidate.searchParams];
  if (
    trusted.protocol !== 'https:' ||
    trusted.port ||
    trustedOrigin.replace(/\/$/, '') !== trusted.origin ||
    candidate.origin !== trusted.origin ||
    candidate.protocol !== 'https:' ||
    candidate.pathname !== checkoutPath ||
    candidate.username ||
    candidate.password ||
    value.includes('#') ||
    fields.length !== 1 ||
    fields[0]?.[0] !== 'return_to' ||
    fields[0][1] !== returnTo ||
    classifyReturnTarget(billingReturnPath).kind !== 'restore'
  )
    return;
  const checkout = new URL(checkoutPath, trusted);
  checkout.searchParams.set('return_to', returnTo);
  return checkout.href;
}

export function FundingReturn({
  requested,
  consume,
  recheck,
}: {
  readonly requested: boolean;
  readonly consume: (standing: SandboxStanding | undefined) => void;
  readonly recheck: SandboxFunding['recheck'];
}) {
  useEffect(() => {
    if (!requested) return;
    let active = true;
    void recheck('return').then((standing) => {
      if (active) consume(standing);
    });
    return () => {
      active = false;
    };
  }, [requested, consume, recheck]);
  return null;
}
