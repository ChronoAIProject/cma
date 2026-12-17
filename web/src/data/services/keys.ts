import type { Service, ServiceSession } from '../../services/client';

export const serviceKeys = {
  session: (
    service: Service,
    viewer: string | undefined,
    scope: string,
    instance: string,
    revision: number,
  ) => [viewer ?? null, service, 'session', scope, instance, revision] as const,
  catalogue: (
    service: Service,
    session: ServiceSession,
    path: string,
    instance: string,
    revision: number,
  ) =>
    [
      session.subject,
      service,
      'catalogue',
      [...session.permissions].sort(),
      path,
      instance,
      revision,
    ] as const,
};
