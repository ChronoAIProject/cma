import { useRef, useState, type Ref } from 'react';
import { useServiceWrite } from '../data/services/write';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { SkeletonRows } from '../ui/Skeleton';
import { Input } from '../ui/Input';
import { ServiceError, type Denied, type Service } from './client';
export type { Page } from '../data/services/catalogue';
export { useServiceCatalogue as usePage } from '../data/services/catalogue';
export function PageStatus({
  busy = false,
  showSkeleton = true,
  error,
  errorRevision,
  retry,
  retryRef,
}: {
  readonly busy?: boolean;
  readonly showSkeleton?: boolean;
  readonly error?: string;
  readonly errorRevision?: number;
  readonly retry: () => void;
  readonly retryRef?: Ref<HTMLButtonElement>;
}) {
  return (
    <>
      {busy && showSkeleton ? <SkeletonRows label="Loading" /> : null}
      {error ? (
        <Alert
          tone="error"
          live={false}
          actions={
            <Button
              ref={retryRef}
              aria-disabled={busy || undefined}
              onClick={() => {
                if (!busy) retry();
              }}
            >
              Try again
            </Button>
          }
        >
          <AsyncStatus kind="error" as="span" message={error} revision={errorRevision} />
        </Alert>
      ) : null}
    </>
  );
}
export interface Field {
  name: string;
  label: string;
  initial?: string;
  required?: boolean;
  pattern?: string;
  maxLength?: number;
  type?: string;
  control?: 'input' | 'textarea';
}
export function WriteForm({
  service,
  path,
  label,
  fields,
  onDone,
  denied,
  method = 'POST',
  revision,
}: {
  readonly service: Service;
  readonly path: string;
  readonly label: string;
  readonly fields: readonly Field[];
  readonly onDone: () => void;
  readonly denied: Denied;
  readonly method?: string;
  readonly revision?: number;
}) {
  const [requestToRetry, setRequestToRetry] = useState<{ key: string; body: string }>();
  const [error, setError] = useState<string>();
  const submitting = useRef(false);
  const { run, isPending: busy } = useServiceWrite(service, path, method, revision);
  async function send(request: { key: string; body: string }) {
    try {
      await run(request.body, request.key);
      setRequestToRetry(undefined);
      onDone();
    } catch (e) {
      if (e instanceof ServiceError && e.status >= 400 && e.status < 500) {
        setRequestToRetry(undefined);
        if ([401, 403].includes(e.status)) denied(e.status);
      }
      setError(e instanceof Error ? e.message : 'The outcome is unknown. Retry this request.');
    }
  }
  return (
    <form
      className="service-form"
      onSubmit={async (event) => {
        event.preventDefault();
        if (submitting.current) return;
        submitting.current = true;
        setError(undefined);
        try {
          const request = requestToRetry ?? {
            key: crypto.randomUUID(),
            body: JSON.stringify(Object.fromEntries(new FormData(event.currentTarget))),
          };
          setRequestToRetry(request);
          await send(request);
        } finally {
          submitting.current = false;
        }
      }}
    >
      {fields.map((field) => (
        <label key={field.name}>
          {field.label}
          {field.control === 'textarea' ? (
            <textarea
              name={field.name}
              defaultValue={field.initial ?? ''}
              required={field.required}
              maxLength={field.maxLength}
              disabled={busy || requestToRetry !== undefined}
            />
          ) : (
            <Input
              name={field.name}
              type={field.type ?? 'text'}
              defaultValue={field.initial ?? ''}
              required={field.required}
              pattern={field.pattern}
              maxLength={field.maxLength}
              disabled={busy || requestToRetry !== undefined}
            />
          )}
        </label>
      ))}
      {error ? (
        <p role="alert">
          {error}
          {requestToRetry ? ' The outcome is unconfirmed. Retry sends the same request.' : ''}
        </p>
      ) : null}
      <div>
        <Button type="submit" variant="primary" disabled={busy}>
          {busy ? 'Submitting…' : requestToRetry ? 'Retry same request' : label}
        </Button>
      </div>
    </form>
  );
}
