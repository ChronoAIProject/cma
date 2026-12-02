import { ProtocolError } from '../../api-client/errors';
import type { Parser } from '../../api-client/schema';

export type FormPath = readonly (string | number)[];

export interface FormIssue {
  readonly path: FormPath;
  readonly code: string;
  readonly message: string;
}

export type DraftValidation<Output> =
  | { readonly valid: true; readonly value: Output; readonly issues: readonly [] }
  | { readonly valid: false; readonly issues: readonly [FormIssue, ...FormIssue[]] };

export type DraftValidator<Input, Output> = (values: Input) => DraftValidation<Output>;

export function validationResult<Output>(
  value: Output,
  issues: readonly FormIssue[],
): DraftValidation<Output> {
  const [first, ...rest] = issues;
  return first ? { valid: false, issues: [first, ...rest] } : { valid: true, value, issues: [] };
}

export function schemaIssue(path: FormPath): FormIssue {
  return { path, code: 'schema', message: 'Check this value.' };
}

/** Collect independent field failures using the existing API parser primitives.
 * The caller supplies the path explicitly, including the index for a repeated field.
 */
export function checkSchema<Value>(
  issues: FormIssue[],
  path: FormPath,
  parse: Parser<Value>,
  input: unknown,
): Value | undefined {
  try {
    return parse(input);
  } catch (cause) {
    if (!(cause instanceof ProtocolError)) throw cause;
    issues.push(schemaIssue(path));
    return undefined;
  }
}

/** Full submission validation always checks the wire contract. An opaque parser
 * failure is a form-level issue because its location cannot be inferred reliably.
 */
export function validateSubmission<Output>(
  parse: Parser<Output>,
  input: unknown,
  issues: readonly FormIssue[],
): DraftValidation<Output> {
  try {
    return validationResult(parse(input), issues);
  } catch (cause) {
    if (!(cause instanceof ProtocolError)) throw cause;
    return { valid: false, issues: [schemaIssue([]), ...issues] };
  }
}
