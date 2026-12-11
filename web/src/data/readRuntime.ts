import { focusManager, type QueryClient } from '@tanstack/react-query';
import type { AuthProvider } from '../auth/types';
import { createQueryClient } from './queryClient';
import type { ReadIdentity } from './readIdentity';

export interface ReadRuntime {
  readonly queryClient: QueryClient;
}

const runtimes = new WeakMap<QueryClient, ReadRuntime>();
const authRuntimes = new WeakMap<AuthProvider, ReadRuntime>();
const providers = new WeakMap<ReadRuntime, AuthProvider>();

export function createReadRuntime(): ReadRuntime {
  return queryReadRuntime(createQueryClient());
}

export function queryReadRuntime(client: QueryClient): ReadRuntime {
  const existing = runtimes.get(client);
  if (existing) return existing;
  const runtime = { queryClient: client };
  runtimes.set(client, runtime);
  return runtime;
}

export function bindAuthRuntime(provider: AuthProvider, runtime: ReadRuntime): void {
  const boundRuntime = authRuntimes.get(provider);
  const boundProvider = providers.get(runtime);
  if ((boundRuntime && boundRuntime !== runtime) || (boundProvider && boundProvider !== provider))
    throw new Error('Read runtime already bound to a different identity provider');
  authRuntimes.set(provider, runtime);
  providers.set(runtime, provider);
}

export function authReadRuntime(provider: AuthProvider): ReadRuntime {
  const runtime = authRuntimes.get(provider);
  if (!runtime) throw new Error('Identity provider has no bound read runtime');
  return runtime;
}

interface Authority {
  readonly viewer: string | undefined;
  readonly epoch: number;
  readonly signal?: AbortSignal;
  readonly canRead: () => boolean;
}

const authorities = new WeakMap<ReadRuntime, Authority>();

export function registerReadAuthority(runtime: ReadRuntime, authority: Authority): () => void {
  authorities.set(runtime, authority);
  const cancelRetired = () =>
    void runtime.queryClient.cancelQueries({
      predicate: (query) => {
        const key = query.queryKey;
        return (
          key[2] === 'scheduled-read' &&
          !(key[0] === null && key[3] === 'auth' && key[4] === 'account') &&
          (!authority.canRead() ||
            authority.signal?.aborted ||
            key[1] !== authority.epoch ||
            (authority.viewer !== undefined && key[0] !== authority.viewer))
        );
      },
    });
  cancelRetired();
  authority.signal?.addEventListener('abort', cancelRetired, { once: true });
  return () => {
    authority.signal?.removeEventListener('abort', cancelRetired);
    if (authorities.get(runtime) === authority) {
      authorities.set(runtime, { ...authority, canRead: () => false });
      void runtime.queryClient.cancelQueries({
        predicate: (query) =>
          query.queryKey[2] === 'scheduled-read' &&
          !(
            query.queryKey[0] === null &&
            query.queryKey[3] === 'auth' &&
            query.queryKey[4] === 'account'
          ),
      });
    }
  };
}

export function readAuthority(runtime: ReadRuntime, identity: ReadIdentity) {
  const bootstrap = identity[0] === null && identity[2] === 'auth' && identity[3] === 'account';
  return {
    get signal() {
      return bootstrap ? undefined : authorities.get(runtime)?.signal;
    },
    canRead: (): boolean => {
      if (bootstrap) return true;
      const authority = authorities.get(runtime);
      return (
        (!authority && !providers.has(runtime)) ||
        (authority !== undefined &&
          authority.canRead() &&
          authority.epoch === identity[1] &&
          (authority.viewer === undefined || authority.viewer === identity[0]) &&
          !authority.signal?.aborted)
      );
    },
  };
}

const consumers = new WeakMap<
  ReadRuntime,
  { count: number; unsubscribe: () => void; wake: Set<() => void>; hide: Set<() => void> }
>();

export function retainReadRuntime(
  runtime: ReadRuntime,
  onForeground?: () => void,
  onHidden?: () => void,
): () => void {
  let retained = consumers.get(runtime);
  if (!retained) {
    const wake = new Set<() => void>();
    const hide = new Set<() => void>();
    runtime.queryClient.mount();
    const unsubscribe = focusManager.subscribe((focused) => {
      if (!focused || document.hidden) {
        for (const pause of hide) pause();
        void runtime.queryClient.cancelQueries({
          predicate: (query) => query.queryKey[2] === 'scheduled-read',
        });
      } else for (const resume of wake) resume();
    });
    retained = { count: 0, unsubscribe, wake, hide };
    consumers.set(runtime, retained);
  }
  retained.count += 1;
  if (onForeground) retained.wake.add(onForeground);
  if (onHidden) retained.hide.add(onHidden);
  return () => {
    if (onForeground) retained!.wake.delete(onForeground);
    if (onHidden) retained!.hide.delete(onHidden);
    retained!.count -= 1;
    if (!retained!.count) {
      retained!.unsubscribe();
      runtime.queryClient.unmount();
      consumers.delete(runtime);
    }
  };
}
