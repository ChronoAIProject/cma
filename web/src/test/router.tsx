import { render, type RenderOptions } from '@testing-library/react';
import type { ReactNode } from 'react';
import { RouterRoot } from '../routing/RouterRoot';

/** Renders a page as the application does: with the one blocker that asks editors before leaving. */
export const renderInRouter = (view: ReactNode, options?: RenderOptions) =>
  render(view, { wrapper: RouterRoot, ...options });
