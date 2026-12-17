import type { CmaWebClient } from '../api/client';
import type { AppRoute } from '../routing/routes';
import type { SandboxActionRequest } from './sandboxActionRequest';
import { SandboxActionObservation } from './useSandboxActionObservation';

export function SandboxActionObservations({
  client,
  requests,
  enabled,
  onSettled,
  onNavigate,
}: {
  readonly client: CmaWebClient;
  readonly requests: readonly SandboxActionRequest[];
  readonly enabled: boolean;
  readonly onSettled: (request: SandboxActionRequest, complete: boolean) => void;
  readonly onNavigate: ((route: AppRoute) => void) | undefined;
}) {
  return requests.map((request) => (
    <SandboxActionObservation
      key={request.key}
      client={client}
      request={request}
      enabled={enabled}
      onSettled={(complete) => onSettled(request, complete)}
      onNavigate={onNavigate}
    />
  ));
}
