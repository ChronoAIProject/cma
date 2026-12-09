import type { ComponentProps } from 'react';
import { lazyRoute } from '../routing/lazyRoute';
import { RouteContentBoundary, RouteLoading } from '../routing/RouteBoundary';

const ConnectionWizardView = lazyRoute(() =>
  import('./ConnectionWizardView').then((module) => ({ default: module.ConnectionWizardView })),
);

export function ConnectionWizardContent(props: ComponentProps<typeof ConnectionWizardView>) {
  return (
    <RouteContentBoundary
      resetKey={props.presentation}
      fallback={<RouteLoading label="Loading connection options" />}
    >
      <ConnectionWizardView {...props} />
    </RouteContentBoundary>
  );
}
