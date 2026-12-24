import { useEffect, useState, type ComponentProps } from 'react';
import { Operations } from '../ConsolePages';
import { UnavailableView } from '../ui/UnavailableView';
import type { Capability } from '../auth/types';
import { RouteLoading } from '../routing/RouteBoundary';
import { RouteModuleLoadError } from '../routing/lazyRoute';
import type { OperatorClient } from '../api/operator';
import { canOpenOperations } from './capabilities';
import { type UsageReportOwner } from '../data/usage/reportOwner';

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
