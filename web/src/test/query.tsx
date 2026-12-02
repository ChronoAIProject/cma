import { notifyManager, QueryClientProvider } from '@tanstack/react-query';
import {
  render,
  renderHook,
  type RenderOptions,
  type RenderHookOptions,
} from '@testing-library/react';
import type { ReactElement, ReactNode } from 'react';
import { createQueryClient } from '../data/queryClient';

function queryWrapper(Outer?: RenderOptions['wrapper']) {
  const client = createQueryClient();
  const defaults = client.getDefaultOptions();
  client.setDefaultOptions({ queries: { ...defaults.queries, retry: false } });
  // Flush query observer notifications along with the other promises inside act().
  notifyManager.setScheduler(queueMicrotask);
  return function Wrapper({ children }: { children: ReactNode }) {
    const content = <QueryClientProvider client={client}>{children}</QueryClientProvider>;
    return Outer ? <Outer>{content}</Outer> : content;
  };
}

export function renderWithQueryClient(view: ReactElement, options?: RenderOptions) {
  return render(view, { ...options, wrapper: queryWrapper(options?.wrapper) });
}

export function renderHookWithQueryClient<Result, Props>(
  hook: (props: Props) => Result,
  options?: RenderHookOptions<Props>,
) {
  return renderHook(hook, { ...options, wrapper: queryWrapper(options?.wrapper) });
}
