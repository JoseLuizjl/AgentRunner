import { useCallback, useEffect, useState, useSyncExternalStore } from "react";

import { ApiError, type SessionEvent, api, send } from "./api";

export type Route =
  | { view: "projects" }
  | { view: "activity" }
  | { view: "sessions" }
  | { view: "session"; id: string }
  | { view: "settings" }
  | { view: "project"; slug: string; tab: "overview" | "tasks" | "roadmap" | "repository" | "knowledge" | "sessions"; item?: string };

const tabs = ["overview", "tasks", "roadmap", "repository", "knowledge", "sessions"] as const;

export function parseRoute(hash: string): Route {
  const parts = hash.replace(/^#\/?/, "").split("/").filter(Boolean).map(decodeURIComponent);
  const [first, second, third, ...rest] = parts;
  if (first === "p" && second) {
    const tab = tabs.find((t) => t === third) ?? "overview";
    const item = rest.length ? rest.join("/") : undefined;
    return { view: "project", slug: second, tab, item };
  }
  if (first === "session" && second) return { view: "session", id: second };
  if (first === "activity") return { view: "activity" };
  if (first === "sessions") return { view: "sessions" };
  if (first === "settings") return { view: "settings" };
  return { view: "projects" };
}

export function href(route: Route): string {
  switch (route.view) {
    case "project":
      return `#/p/${encodeURIComponent(route.slug)}/${route.tab}${route.item ? `/${route.item.split("/").map(encodeURIComponent).join("/")}` : ""}`;
    case "session":
      return `#/session/${encodeURIComponent(route.id)}`;
    default:
      return `#/${route.view}`;
  }
}

function subscribeHash(callback: () => void) {
  window.addEventListener("hashchange", callback);
  return () => window.removeEventListener("hashchange", callback);
}

export function useRoute(): Route {
  const hash = useSyncExternalStore(subscribeHash, () => window.location.hash);
  return parseRoute(hash);
}

type Listener = () => void;
const listeners = new Set<Listener>();
let source: EventSource | null = null;
let connectedBefore = false;

function notifyListeners() {
  listeners.forEach((listener) => listener());
}

function ensureEvents() {
  if (source || typeof EventSource === "undefined") return;
  source = new EventSource("/api/v1/events");
  source.addEventListener("change", notifyListeners);
  source.onopen = () => {
    if (connectedBefore) notifyListeners();
    connectedBefore = true;
  };
  source.onerror = () => {
    source?.close();
    source = null;
    window.setTimeout(ensureEvents, 5000);
  };
}

export function onDataChange(listener: Listener): () => void {
  ensureEvents();
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useLiveUpdates(callback: () => void) {
  useEffect(() => {
    let timer: number | undefined;
    const unsubscribe = onDataChange(() => {
      window.clearTimeout(timer);
      timer = window.setTimeout(callback, 400);
    });
    return () => {
      unsubscribe();
      window.clearTimeout(timer);
    };
  }, [callback]);
}

/**
 * A session's events, loaded once and then extended with whatever came after the last one each
 * time the server reports a change. Changes that arrive during a fetch trigger one more pass.
 */
export function useSessionEvents(id: string): { events: SessionEvent[]; error: ApiError | null; loaded: boolean } {
  const [events, setEvents] = useState<SessionEvent[]>([]);
  const [error, setError] = useState<ApiError | null>(null);
  const [loaded, setLoaded] = useState(false);
  useEffect(() => {
    let cancelled = false;
    let last = 0;
    let running = false;
    let again = false;
    setEvents([]);
    setError(null);
    setLoaded(false);
    const pull = async () => {
      if (running) {
        again = true;
        return;
      }
      running = true;
      try {
        do {
          again = false;
          let more = true;
          while (more && !cancelled) {
            const page = await api<{ events: SessionEvent[]; more: boolean }>(`/sessions/${encodeURIComponent(id)}/events?after=${last}`);
            if (cancelled) return;
            const fresh = page.events;
            const newest = fresh.at(-1);
            if (newest) {
              last = newest.id;
              setEvents((previous) => previous.concat(fresh));
            }
            more = page.more;
          }
        } while (again && !cancelled);
        if (!cancelled) setError(null);
      } catch (failure: unknown) {
        if (!cancelled) setError(failure instanceof ApiError ? failure : new ApiError(0, String(failure)));
      } finally {
        running = false;
        if (!cancelled) setLoaded(true);
      }
    };
    void pull();
    const unsubscribe = onDataChange(() => void pull());
    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [id]);
  return { events, error, loaded };
}

export interface Loadable<T> {
  data: T | null;
  error: ApiError | null;
  loading: boolean;
  reload: () => void;
}

export function useApi<T>(path: string | null): Loadable<T> {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<ApiError | null>(null);
  const [loading, setLoading] = useState<boolean>(path !== null);
  const [version, setVersion] = useState(0);
  const reload = useCallback(() => setVersion((v) => v + 1), []);
  useLiveUpdates(reload);
  useEffect(() => {
    if (path === null) return;
    let cancelled = false;
    setLoading(true);
    api<T>(path)
      .then((result) => {
        if (!cancelled) {
          setData(result);
          setError(null);
        }
      })
      .catch((failure: unknown) => {
        if (!cancelled) setError(failure instanceof ApiError ? failure : new ApiError(0, String(failure)));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [path, version]);
  return { data, error, loading, reload };
}

export interface Action {
  run: <T>(method: "POST" | "PATCH", path: string, body: unknown) => Promise<T | null>;
  pending: boolean;
  error: string | null;
  clear: () => void;
}

/** Sends a change and refreshes every view on success; failures are kept for display. */
export function useAction(): Action {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = useCallback(async <T,>(method: "POST" | "PATCH", path: string, body: unknown): Promise<T | null> => {
    setPending(true);
    setError(null);
    try {
      const result = await send<T>(method, path, body);
      notifyListeners();
      return result;
    } catch (failure: unknown) {
      setError(failure instanceof Error ? failure.message : String(failure));
      return null;
    } finally {
      setPending(false);
    }
  }, []);
  const clear = useCallback(() => setError(null), []);
  return { run, pending, error, clear };
}
