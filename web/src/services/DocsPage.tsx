import { lazyRoute } from '../routing/lazyRoute';
import type { AppRoute } from '../routing/routes';

const EventGatewayDocs = lazyRoute(() =>
  import('./EventGatewayDocs').then((module) => ({ default: module.EventGatewayDocs })),
);
const TaskDocs = lazyRoute(() =>
  import('./TaskDocs').then((module) => ({ default: module.TaskDocs })),
);

export function DocsPage({
  view,
  onNavigate,
}: {
  readonly view: Extract<AppRoute, { kind: 'docs' }>['view'];
  readonly onNavigate: (route: AppRoute) => void;
}) {
  return view === 'event_gateway_protocol' ? (
    <EventGatewayDocs onNavigate={onNavigate} />
  ) : (
    <TaskDocs view={view} onNavigate={onNavigate} />
  );
}
