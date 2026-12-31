import type { AppRoute } from './routes';
import { table } from './table';

export function routeLoadingLabel(route: AppRoute): string {
  if (route.kind === 'docs') return 'Loading documentation';
  if (route.kind === 'artifacts' || route.kind === 'document') return 'Opening Artifacts';
  return `Loading ${table[route.kind].title}`;
}
