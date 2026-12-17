import { focusManager, onlineManager, type QueryClient } from '@tanstack/react-query';
import type { AuthProvider } from '../auth/types';
import { createQueryClient } from './queryClient';
import type { ReadIdentity } from './readIdentity';

export interface ReadRuntime {
  readonly queryClient: QueryClient;
}

const runtimes = new WeakMap<QueryClient, ReadRuntime>();
const authRuntimes = new WeakMap<Pick<AuthProvider, 'current'>, ReadRuntime>();
const providers = new WeakMap<ReadRuntime, AuthProvider>();
const backgroundedAt = new WeakMap<ReadRuntime, number>();

export const foregroundAccount = (runtime: ReadRuntime) => ({
  provider: providers.get(runtime),
  after: backgroundedAt.get(runtime) ?? -Infinity,
});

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
  const runtime = boundAccountRuntime(provider);
  if (!runtime) throw new Error('Identity provider has no bound read runtime');
  return runtime;
}

export const boundAccountRuntime = (provider: Pick<AuthProvider, 'current'>) =>
  authRuntimes.get(provider);

interface Authority {
  readonly viewer: string | undefined;
  readonly epoch: number;
  readonly signal?: AbortSignal;
  readonly canRead: () => boolean;
}

const authorities = new WeakMap<ReadRuntime, Authority>();

function isProtectedRead(key: readonly unknown[]) {
  return (
    key[2] === 'scheduled-read' && !(key[0] === null && key[3] === 'auth' && key[4] === 'account')
  );
}

export function registerReadAuthority(runtime: ReadRuntime, authority: Authority): () => void {
  authorities.set(runtime, authority);
  const cancel = (all: boolean) =>
    void runtime.queryClient.cancelQueries({
      predicate: ({ queryKey: key }) =>
        isProtectedRead(key) &&
        (all ||
          !authority.canRead() ||
          authority.signal?.aborted ||
          key[1] !== authority.epoch ||
          (authority.viewer !== undefined && key[0] !== authority.viewer)),
    });
  const cancelRetired = () => cancel(false);
  cancelRetired();
  authority.signal?.addEventListener('abort', cancelRetired, { once: true });
  return () => {
    authority.signal?.removeEventListener('abort', cancelRetired);
    if (authorities.get(runtime) === authority) {
      authorities.set(runtime, { ...authority, canRead: () => false });
      cancel(true);
    }
  };
}

export function readAuthority(runtime: ReadRuntime, identity: ReadIdentity) {
  const bootstrap = identity[0] === null && identity[2] === 'auth' && identity[3] === 'account';
  return {
    bootstrap,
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

const accountLifecycle = new WeakMap<ReadRuntime, (foreground: boolean) => void>();

export const observesAccountLifecycle = (runtime: ReadRuntime) => accountLifecycle.has(runtime);

export function canObservePage() {
  return focusManager.isFocused() && !document.hidden && onlineManager.isOnline();
}

export function registerAccountLifecycle(
  runtime: ReadRuntime,
  callback: (foreground: boolean) => void,
) {
  accountLifecycle.set(runtime, callback);
  const release = retainReadRuntime(runtime);
  return () => {
    if (accountLifecycle.get(runtime) === callback) accountLifecycle.delete(runtime);
    release();
  };
}

const consumers = new WeakMap<
  ReadRuntime,
  { unsubscribe: () => void; listeners: Set<{ onForeground?: () => void; onHidden?: () => void }> }
>();

export function retainReadRuntime(
  runtime: ReadRuntime,
  onForeground?: () => void,
  onHidden?: () => void,
): () => void {
  let retained = consumers.get(runtime);
  if (!retained) {
    const listeners = new Set<{ onForeground?: () => void; onHidden?: () => void }>();
    let available = canObservePage();
    const onAvailability = () => {
      const next = canObservePage();
      if (next === available) {
        if (next && !observesAccountLifecycle(runtime))
          for (const listener of listeners) listener.onForeground?.();
        return;
      }
      available = next;
      if (!available) {
        backgroundedAt.set(runtime, Date.now());
        accountLifecycle.get(runtime)?.(false);
        for (const listener of listeners) listener.onHidden?.();
        void runtime.queryClient.cancelQueries({
          predicate: (query) => query.queryKey[2] === 'scheduled-read',
        });
      } else {
        accountLifecycle.get(runtime)?.(true);
        for (const listener of listeners) listener.onForeground?.();
      }
    };
    const unsubscribeFocus = focusManager.subscribe(onAvailability);
    const unsubscribeOnline = onlineManager.subscribe(onAvailability);
    runtime.queryClient.mount();
    retained = {
      listeners,
      unsubscribe() {
        unsubscribeFocus();
        unsubscribeOnline();
      },
    };
    consumers.set(runtime, retained);
  }
  const listener = { onForeground, onHidden };
  retained.listeners.add(listener);
  return () => {
    if (retained.listeners.delete(listener) && !retained.listeners.size) {
      retained.unsubscribe();
      runtime.queryClient.unmount();
      consumers.delete(runtime);
    }
  };
}
