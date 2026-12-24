import { render, type RenderOptions } from '@testing-library/react';
import type { ReactElement } from 'react';
import { RouterRoot } from '../routing/RouterRoot';

/** Renders a page as the application does: with the one blocker that asks editors before leaving. */
export const renderInRouter = (view: ReactElement, options?: RenderOptions) =>
  render(view, { wrapper: RouterRoot, ...options });
