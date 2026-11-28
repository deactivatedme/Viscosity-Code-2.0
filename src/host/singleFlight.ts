type Batch<T> = {
  value: T;
  done: Promise<void>;
  resolve: () => void;
  reject: (error: unknown) => void;
};

/** Keep one RPC active and merge consecutive pending updates when permitted. */
export class SingleFlight<T> {
  private queued: Batch<T>[] = [];
  private active?: Promise<void>;
  private closed = false;

  constructor(
    private readonly send: (value: T) => Promise<unknown>,
    private readonly merge: (previous: T, next: T) => T | undefined,
    private readonly onError?: (error: unknown) => void,
  ) {}

  push(value: T): Promise<void> {
    if (this.closed) return Promise.resolve();
    const last = this.queued.at(-1);
    if (last) {
      const merged = this.merge(last.value, value);
      if (merged !== undefined) {
        last.value = merged;
        return last.done;
      }
    }
    let resolve!: () => void;
    let reject!: (error: unknown) => void;
    const done = new Promise<void>((settled, failed) => {
      resolve = settled;
      reject = failed;
    });
    this.queued.push({ value, done, resolve, reject });
    this.pump();
    return done;
  }

  get idle() {
    return this.active === undefined && this.queued.length === 0;
  }

  drained(): Promise<void> {
    return this.queued.at(-1)?.done ?? this.active ?? Promise.resolve();
  }

  close(mode: "flush" | "drop") {
    this.closed = true;
    if (mode === "drop") {
      for (const batch of this.queued.splice(0)) batch.resolve();
    }
    return this.drained();
  }

  private pump() {
    if (this.active) return;
    const batch = this.queued.shift();
    if (!batch) return;
    this.active = batch.done;
    void Promise.resolve()
      .then(() => this.send(batch.value))
      .catch((error: unknown) => {
        if (this.onError) this.onError(error);
        else batch.reject(error);
      })
      .finally(() => {
        this.active = undefined;
        batch.resolve();
        this.pump();
      });
  }
}
