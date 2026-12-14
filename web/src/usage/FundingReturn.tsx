import { useEffect } from 'react';
import { billingReturnPath, classifyReturnTarget } from '../auth/returnTarget';
import type { SandboxStanding } from '@cma/client';
import type { SandboxFunding } from '../data/sandboxStanding';

export function fundingCheckoutLink(value: string | undefined, origin = window.location.origin) {
  if (!value || !URL.canParse(value)) return undefined;
  const url = new URL(value);
  const [returnTo, ...duplicates] = url.searchParams.getAll('return_to');
  if (!returnTo || duplicates.length || !URL.canParse(returnTo)) return undefined;
  const destination = new URL(returnTo);
  const target = destination.pathname + destination.search;
  if (
    url.protocol !== 'https:' ||
    url.username ||
    url.password ||
    value.includes('#') ||
    destination.origin !== origin ||
    destination.username ||
    destination.password ||
    returnTo.includes('#') ||
    target !== billingReturnPath ||
    classifyReturnTarget(target).kind !== 'restore'
  )
    return undefined;
  return value;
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
    void recheck().then((standing) => {
      if (active) consume(standing);
    });
    return () => {
      active = false;
    };
  }, [requested, consume, recheck]);
  return null;
}
