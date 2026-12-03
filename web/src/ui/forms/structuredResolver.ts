import {
  get,
  set,
  type FieldError,
  type FieldErrors,
  type FieldPath,
  type FieldValues,
  type Resolver,
  type UseFormReturn,
} from 'react-hook-form';
import type { Parser } from '../../api-client/schema';
import {
  validateSubmission,
  schemaIssue,
  type DraftValidator,
  type FormIssue,
  type FormPath,
} from './structuredValidation';

const reserved = new Set(['__proto__', 'prototype', 'constructor', 'root']);

function fieldName(path: FormPath): string | undefined {
  if (!path.length || typeof path[0] !== 'string') return undefined;
  if (
    path.some((part) =>
      typeof part === 'number'
        ? !Number.isSafeInteger(part) || part < 0 || part >= 2 ** 32 - 1
        : !/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(part) || reserved.has(part),
    )
  )
    return undefined;
  return path.join('.');
}

const contains = (parent: string, child: string) =>
  parent === child || child.startsWith(parent + '.');

function addIssue(errors: Map<string, FieldError>, name: string, issue: FormIssue) {
  const previous = errors.get(name);
  // Codes belong to the validator, but use own properties even if a code
  // happens to collide with a property of Object.prototype.
  const code = issue.code;
  const types = { ...previous?.types };
  const existing = Object.hasOwn(types, code) ? types[code] : undefined;
  const messages =
    existing === undefined
      ? issue.message
      : [...(Array.isArray(existing) ? existing : [String(existing)]), issue.message];
  Object.defineProperty(types, code, { value: messages, enumerable: true });
  errors.set(name, {
    type: previous?.type ?? code,
    message: previous?.message ?? issue.message,
    types,
  });
}

function errorEntries(
  issues: readonly FormIssue[],
  values: FieldValues,
  names: readonly string[] = [],
  root = 'root.validation',
): Map<string, FieldError> {
  for (const name of names) {
    const parts = name.split('.').map((part) => (/^\d+$/.test(part) ? Number(part) : part));
    if (fieldName(parts) !== name) throw new Error('Expected a dotted form field path.');
  }
  const mapped = issues.map((issue) => {
    const name = fieldName(issue.path);
    return { name: name ?? root, issue: name || !issue.path.length ? issue : schemaIssue([]) };
  });
  const errors = new Map<string, FieldError>();
  for (const { name, issue } of mapped) {
    const group =
      name !== root &&
      (Array.isArray(get(values, name)) ||
        mapped.some((other) => other.name !== name && contains(name, other.name)) ||
        names.some((field) => field !== name && contains(name, field)));
    addIssue(errors, group ? name + '.root' : name, issue);
  }
  // RHF's named trigger only inspects the requested names. A group or
  // unlocated failure must also invalidate a requested descendant.
  const namedIssue = names.some((name) =>
    mapped.some((entry) => entry.name !== root && contains(name, entry.name)),
  );
  if (!namedIssue) {
    for (const name of names) {
      for (const entry of mapped) {
        if (entry.name === root || contains(entry.name, name)) addIssue(errors, name, entry.issue);
      }
    }
  }
  return errors;
}

export function structuredResolver<Input extends FieldValues, Output extends FieldValues>(
  parse: Parser<Output>,
  collectIssues: (values: Input) => readonly FormIssue[],
): Resolver<Input, unknown, Output> {
  return (values, _context, options) => {
    const result = validateSubmission(parse, values, collectIssues(values));
    if (result.valid) return { values: result.value, errors: {} };
    const errors: FieldErrors<Input> = {};
    for (const [name, error] of errorEntries(result.issues, values, options.names))
      set(errors, name, error);
    return { values: {}, errors };
  };
}

export interface FormStep<Input extends FieldValues> {
  readonly fields: readonly FieldPath<Input>[];
  readonly validate: DraftValidator<Input, unknown>;
}

/** Validate a wizard step against its independent contract and report its
 * outcome directly. Submission still uses the full structured resolver.
 */
export function triggerFormStep<Input extends FieldValues>(
  form: Pick<UseFormReturn<Input>, 'getValues' | 'clearErrors' | 'setError'>,
  step: FormStep<Input>,
): boolean {
  const values = form.getValues();
  const result = step.validate(values);
  form.clearErrors([...step.fields]);
  form.clearErrors('root.step');
  if (result.valid) return true;
  const issues = result.issues.map((issue) => {
    const name = fieldName(issue.path);
    return name && step.fields.some((field) => contains(field, name) || contains(name, field))
      ? issue
      : { ...issue, path: [] };
  });
  for (const [name, error] of errorEntries(issues, values, step.fields, 'root.step')) {
    form.setError(name as FieldPath<Input>, error);
  }
  return false;
}

/** Bind already structured server issues using the same field projection. */
export function setFormIssues<Input extends FieldValues>(
  form: Pick<UseFormReturn<Input>, 'getValues' | 'setError'>,
  issues: readonly FormIssue[],
): void {
  for (const [name, error] of errorEntries(issues, form.getValues(), [], 'root.server')) {
    form.setError(name as FieldPath<Input>, error);
  }
}
