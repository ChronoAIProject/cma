import { serviceRequest, type Service } from '../../services/client';
import { useCommand } from '../command';

export function useServiceWrite(service: Service, path: string, method: string, revision?: number) {
  return useCommand({
    send: (body: string, { idempotencyKey, signal }) =>
      serviceRequest(service, path, {
        method,
        body,
        signal,
        headers: {
          'Idempotency-Key': idempotencyKey,
          ...(revision === undefined ? {} : { 'If-Match': String(revision) }),
        },
      }),
  });
}
