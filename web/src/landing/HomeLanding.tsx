import { useAuth } from '../auth/context';
import { legalTermsOf } from '../auth/types';
import { RouteLoading } from '../routing/RouteBoundary';
import { SignInLanding } from './SignInLanding';

export function HomeLanding() {
  const { state, signIn } = useAuth();
  if (state.status === 'checking') return <RouteLoading label="Loading" />;
  return (
    <SignInLanding legalTerms={legalTermsOf(state)} onSignIn={() => signIn('/agent-manager')} />
  );
}
