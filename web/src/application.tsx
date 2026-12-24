// First, so that a sheet of an unconverted page can still adjust a shared control.
import './styles/app.css';
import { createClient } from '@cma/client';
import { App } from './App';
import { ToastRegion } from './ui/ToastRegion';
import type { AuthProvider } from './auth/types';
import { currentTransportUser } from './auth/retryMetadata';
import { replicaRecoveryEnabled } from './agent/transport/recoveryConfig';
import { readRetryDelay } from './agent/transport/readRetry';
import { CmaClientProvider } from './api/context';
import { createRestWebClient } from './api/rest';
import { createProfileViewsClient } from './api/profiles';
import { createCreationClient } from './api/creation';
import { createOperatorClient } from './operator/client';
import { createTriggerPublisherClient } from './trigger-publisher/client';
import { createPublicClient } from './public/client';

export function createApplication(identityProvider: AuthProvider) {
  const sdk = createClient();
  const client = createRestWebClient(sdk, {
    storage: sessionStorage,
    recovery: { enabled: replicaRecoveryEnabled, delay: readRetryDelay },
    currentUser: currentTransportUser(identityProvider),
  });
  const profiles = createProfileViewsClient(sdk);
  const creation = createCreationClient(sdk);
  const operator = createOperatorClient(sdk);
  const publisher = createTriggerPublisherClient(sdk);
  const publicClient = createPublicClient(sdk);
  return (
    <CmaClientProvider
      client={client}
      profiles={profiles}
      creation={creation}
      operator={operator}
      publisher={publisher}
      publicClient={publicClient}
    >
      <App />
      <ToastRegion />
    </CmaClientProvider>
  );
}
