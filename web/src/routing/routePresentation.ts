import { pageTitle, type AppRoute } from './routes';

export function routeLoadingLabel(route: AppRoute): string {
  if (route.kind === 'docs') return 'Loading documentation';
  if (route.kind === 'artifacts' || route.kind === 'document') return 'Opening Artifacts';
  return `Loading ${pageTitle(route.kind)}`;
}
