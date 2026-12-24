import type { ComponentProps } from 'react';
import { Operations } from '../ConsolePages';
import { UnavailableView } from '../ConsoleViews';
import type { Capability } from '../auth/types';
import { RouteLoading } from '../routing/RouteBoundary';
import { useRouteModule } from '../routing/useRouteModule';
import type { OperatorClient } from './client';
import { canOpenOperations } from './capabilities';
import { type UsageReportOwner } from '../usage/metrics/reportOwner';

export function OperationsRoute({
  operator,
  capabilities,
  principal,
  bindingDiagnostics = false,
}: {
  readonly operator?: OperatorClient;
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
      capabilities={capabilities}
      principal={principal}
      bindingDiagnostics={bindingDiagnostics}
    />
  );
}

function OperationsContent(props: ComponentProps<typeof Operations>) {
  const module = useRouteModule(Operations);
  if (!module) return <RouteLoading label="Loading Operations" />;
  return <module.default {...props} />;
}
