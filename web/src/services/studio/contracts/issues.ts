export type RuleIssue = Readonly<{ message: string; path?: string }>;

export function addIssue(issues: RuleIssue[], path: string, message?: string) {
  if (message) issues.push({ path, message });
}

export function throwFirst(issues: readonly RuleIssue[]) {
  const [first] = issues;
  if (first) throw new Error(first.path ? `${first.path}: ${first.message}` : first.message);
}
