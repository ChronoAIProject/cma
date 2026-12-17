import { useRef } from 'react';
import type { NavigationState } from './navigation';
import { runtimeAttention } from './runtimeAttention';

export interface EnvironmentNavigationHandle {
  openEnvironments(options?: {
    readonly scope?: 'personal';
    readonly sandboxId?: string;
    readonly status?: 'failed';
  }): void;
}

export function useEnvironmentNavigation(
  navigation: NavigationState,
  accepted: ReadonlySet<string>,
  unknown: ReadonlySet<string>,
) {
  const ref = useRef<EnvironmentNavigationHandle>(null);
  const attention = runtimeAttention(navigation, { accepted, unknown });
  return {
    ref,
    attention,
    home: {
      attention,
      onEnvironments: () => ref.current!.openEnvironments({ scope: 'personal' }),
      onReviewRuntime: () =>
        ref.current!.openEnvironments({
          scope: 'personal',
          status: 'failed',
          sandboxId:
            attention.failedSandboxes.length === 1
              ? attention.failedSandboxes[0]?.sandboxId
              : undefined,
        }),
    },
  };
}
