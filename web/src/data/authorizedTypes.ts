export interface AuthorizedValue<Value> {
  readonly value: Value;
  readonly revalidateAt?: string | null;
  readonly refreshAt?: string | null;
}
export type AuthorizedRead<Value> =
  | { readonly status: 'loading' }
  | {
      readonly status: 'error';
      readonly message: string;
      readonly httpStatus?: number;
      readonly transient?: true;
      readonly retryAt?: number;
    }
  | {
      readonly status: 'ready';
      readonly value: Value;
      readonly stale?: boolean;
      readonly refreshError?: string;
      readonly retainedUntil?: number;
      readonly retryAt?: number;
    };
