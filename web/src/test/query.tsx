import { QueryClientProvider } from '@tanstack/react-query';
import {
  render,
  renderHook,
  type RenderOptions,
  type RenderHookOptions,
} from '@testing-library/react';
import type { ReactElement, ReactNode } from 'react';
import { createQueryClient } from '../data/queryClient';
import { RouterRoot } from '../routing/RouterRoot';
import { flushQueryNotificationsInAct } from '../data/testing/queryNotifications.test-support';

type QueryClient = ReturnType<typeof createQueryClient>;

function queryWrapper(Outer?: RenderOptions['wrapper'], providedClient?: QueryClient) {
  const client = providedClient ?? createQueryClient();
  if (!providedClient) {
    const defaults = client.getDefaultOptions();
    client.setDefaultOptions({ queries: { ...defaults.queries, retry: false } });
  }
  flushQueryNotificationsInAct();
  function Wrapper({ children }: { children: ReactNode }) {
    const content = <QueryClientProvider client={client}>{children}</QueryClientProvider>;
    return Outer ? <Outer>{content}</Outer> : content;
  }
  return { client, Wrapper };
}

export function renderWithQueryClient(
  view: ReactElement,
  { queryClient, ...options }: RenderOptions & { queryClient?: QueryClient } = {},
) {
  const { client, Wrapper } = queryWrapper(options.wrapper, queryClient);
  return { ...render(view, { ...options, wrapper: Wrapper }), queryClient: client };
}

/** The same for a page with an editor, which the application asks before the reader leaves. */
export const renderPageWithQueryClient = (
  view: ReactElement,
  options?: Parameters<typeof renderWithQueryClient>[1],
) => renderWithQueryClient(view, { wrapper: RouterRoot, ...options });

export function renderHookWithQueryClient<Result, Props>(
  hook: (props: Props) => Result,
  options?: RenderHookOptions<Props>,
) {
  return renderHook(hook, { ...options, wrapper: queryWrapper(options?.wrapper).Wrapper });
}
