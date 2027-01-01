import { useEffect, useState, type ComponentProps } from 'react';
import { Operations } from '../ConsolePages';
import { UnavailableView } from '../ConsoleViews';
import type { Capability } from '../auth/types';
import type { NotificationsClient } from '../data/notifications/queries';
import { RouteLoading } from '../routing/RouteBoundary';
import { RouteModuleLoadError } from '../routing/lazyRoute';
import type { OperatorClient } from './client';
import { canOpenOperations } from './capabilities';
import { type UsageReportOwner } from '../usage/metrics/reportOwner';

export function OperationsRoute({
  operator,
  notifications,
  capabilities,
  principal,
  bindingDiagnostics = false,
}: {
  readonly operator?: OperatorClient;
  readonly notifications?: NotificationsClient;
  readonly capabilities: readonly Capability[];
  readonly principal: UsageReportOwner;
  readonly bindingDiagnostics?: boolean;
}) {
  if (operator === undefined || !canOpenOperations(capabilities))
    return (
      <UnavailableView
        title="Operations unavailable"
        reason="Operations is for CMA operators. Ask your CMA administrator if you need access."
      />
    );
  return (
    <OperationsContent
      client={operator}
      notifications={notifications}
      capabilities={capabilities}
      principal={principal}
      bindingDiagnostics={bindingDiagnostics}
    />
  );
}

function OperationsContent(props: ComponentProps<typeof Operations>) {
  const [module, setModule] = useState(Operations.getModule);
  const [failure, setFailure] = useState<RouteModuleLoadError>();
  useEffect(() => {
    if (module) return;
    let current = true;
    void Operations.load().then(
      (loaded) => {
        if (current) setModule(loaded);
      },
      (error: RouteModuleLoadError) => {
        if (current) setFailure(error);
      },
    );
    return () => {
      current = false;
    };
  }, [module]);
  if (failure) throw failure;
  if (!module) return <RouteLoading label="Loading Operations" />;
  return <module.default {...props} />;
}
