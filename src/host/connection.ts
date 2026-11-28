import type { ErrorCode } from "../protocol/generated/ErrorCode";
import type { Events, Methods } from "../protocol/methods";

export interface HostConnection {
  kind: "tauri" | "ws";
  call<M extends keyof Methods>(
    method: M,
    params: Methods[M]["params"],
  ): Promise<Methods[M]["result"]>;
  on<E extends keyof Events>(
    event: E,
    handler: (payload: Events[E]) => void,
  ): () => void;
  close(): void;
}

export class HostError extends Error {
  constructor(
    public readonly code: ErrorCode,
    message: string,
    public readonly details?: unknown,
  ) {
    super(message);
    this.name = "HostError";
  }

  static from(value: unknown): HostError {
    if (value instanceof HostError) return value;
    if (
      value &&
      typeof value === "object" &&
      "code" in value &&
      "message" in value &&
      typeof value.code === "string" &&
      typeof value.message === "string"
    ) {
      return new HostError(
        value.code as ErrorCode,
        value.message,
        "details" in value ? value.details : undefined,
      );
    }
    return new HostError(
      "internal",
      value instanceof Error ? value.message : String(value),
    );
  }
}

export function eventListeners() {
  const handlers = new Map<string, Set<(payload: unknown) => void>>();
  return {
    on<E extends keyof Events>(
      event: E,
      handler: (payload: Events[E]) => void,
    ) {
      let collection = handlers.get(event);
      if (!collection) {
        collection = new Set();
        handlers.set(event, collection);
      }
      const callback = (payload: unknown) => handler(payload as Events[E]);
      collection.add(callback);
      return () => collection.delete(callback);
    },
    emit(event: string, payload: unknown) {
      for (const handler of handlers.get(event) ?? []) handler(payload);
    },
    clear() {
      handlers.clear();
    },
  };
}
