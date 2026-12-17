import { AsyncStatus } from '../ui/AsyncStatus';
import { lazy, Suspense, type ComponentProps } from 'react';
import type { DeliveryFlowCanvas } from './DeliveryFlowCanvas';

// The graph engine is only downloaded when someone opens Event Gateway.
const Canvas = lazy(() =>
  import('./DeliveryFlowCanvas').then((module) => ({ default: module.DeliveryFlowCanvas })),
);
export function DeliveryFlow(props: ComponentProps<typeof DeliveryFlowCanvas>) {
  return (
    <Suspense
      fallback={
        <AsyncStatus className="delivery-flow" live="polite" aria-label="Loading delivery map" />
      }
    >
      <Canvas {...props} />
    </Suspense>
  );
}
