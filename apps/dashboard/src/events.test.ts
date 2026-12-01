import { afterEach, describe, expect, it, vi } from "vitest";

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  private handlers = new Map<string, () => void>();

  constructor(public url: string) {
    FakeEventSource.instances.push(this);
  }

  addEventListener(name: string, handler: () => void) {
    this.handlers.set(name, handler);
  }

  emit(name: string) {
    this.handlers.get(name)?.();
  }

  close() {}
}

function connection(index: number): FakeEventSource {
  const instance = FakeEventSource.instances[index];
  if (!instance) throw new Error(`connection ${index} was not opened`);
  return instance;
}

describe("live updates", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  it("refreshes after the change stream reconnects", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("EventSource", FakeEventSource);
    FakeEventSource.instances = [];
    const { onDataChange } = await import("./hooks");
    const listener = vi.fn();
    const unsubscribe = onDataChange(listener);

    const first = connection(0);
    first.onopen?.();
    expect(listener).not.toHaveBeenCalled();
    first.emit("change");
    expect(listener).toHaveBeenCalledTimes(1);

    first.onerror?.();
    vi.advanceTimersByTime(5000);
    const second = connection(1);
    second.onopen?.();
    expect(listener).toHaveBeenCalledTimes(2);
    unsubscribe();
  });
});
