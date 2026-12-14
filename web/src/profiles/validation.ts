export type FieldErrors = Readonly<Record<string, string>>;

export function isSkillVersion(value: string | undefined): value is string {
  return value !== undefined && value.length <= 20 && /^(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(value);
}
