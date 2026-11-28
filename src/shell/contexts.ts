const contexts = new Map<string, boolean>();

export function setContext(key: string, value: boolean) {
  contexts.set(key, value);
}

export function getContext(key: string) {
  return contexts.get(key) ?? false;
}
