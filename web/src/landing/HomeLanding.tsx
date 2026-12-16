import { useAuth } from '../auth/context';
import { useAccessGate } from '../auth/useAccessGate';
import { legalTermsOf } from '../auth/types';
import { RouteLoading } from '../routing/RouteBoundary';
import { ShellLoading } from '../ui/Skeleton';
import { SignInLanding } from './SignInLanding';

export function HomeLanding() {
  const { state, signIn } = useAuth();
  const gate = useAccessGate();
  if (gate.state === 'checking') {
    return document.documentElement.hasAttribute('data-cma-startup') ? (
      <ShellLoading label="Loading" branded />
    ) : (
      <RouteLoading label="Loading" />
    );
  }
  return (
    <SignInLanding legalTerms={legalTermsOf(state)} onSignIn={() => signIn('/agent-manager')} />
  );
}
