const scopes = new WeakMap<object, number>();
let nextScope = 0;

export function resourceScopeId(source: object | undefined) {
  if (!source) return null;
  let id = scopes.get(source);
  if (id === undefined) {
    id = ++nextScope;
    scopes.set(source, id);
  }
  return id;
}
