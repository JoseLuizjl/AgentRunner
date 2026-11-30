export function plural(count: number, word: string, pluralWord = `${word}s`): string {
  return `${count} ${count === 1 ? word : pluralWord}`;
}

export function relative(iso: string | null | undefined, now: Date = new Date()): string {
  if (!iso) return "";
  const then = new Date(iso);
  const seconds = Math.round((now.getTime() - then.getTime()) / 1000);
  if (Number.isNaN(seconds)) return "";
  if (seconds < 0) {
    return then.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  }
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`;
  const sameDay = then.toDateString() === now.toDateString();
  if (sameDay) return `Today, ${then.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}`;
  const days = Math.floor(seconds / 86400);
  if (days < 1) return "Yesterday";
  if (days < 7) return `${days} d`;
  if (days < 30) return `${Math.floor(days / 7)} w`;
  return then.toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

export function duration(fromIso: string | null | undefined, toIso?: string | null, now: Date = new Date()): string {
  if (!fromIso) return "";
  const end = toIso ? new Date(toIso) : now;
  const minutes = Math.max(0, Math.round((end.getTime() - new Date(fromIso).getTime()) / 60000));
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours} h` : `${Math.floor(hours / 24)} d`;
}

export function compactNumber(value: number): string {
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1).replace(/\.0$/, "")}k`;
  return String(value);
}

export function tileColor(text: string): string {
  let hash = 0;
  for (const character of text) hash = (hash * 31 + character.charCodeAt(0)) >>> 0;
  return `c${hash % 6}`;
}

export function titleCase(text: string): string {
  return text.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase());
}

export function priorityLabel(priority: string): string {
  return titleCase(priority);
}

export function projectsSentence(statuses: string[]): string {
  if (statuses.length === 0) return "No projects registered yet.";
  const needs = statuses.filter((s) => s === "needs_you").length;
  const working = statuses.filter((s) => s === "working").length;
  const waiting = statuses.filter((s) => s === "waiting").length;
  const parts: string[] = [];
  const words = ["No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine"];
  const say = (n: number) => words[n] ?? String(n);
  if (needs) parts.push(`${say(needs)} ${needs === 1 ? "needs" : "need"} you`);
  if (working) parts.push(`${say(working).toLowerCase()} ${working === 1 ? "is" : "are"} being worked on`);
  if (waiting) parts.push(`${say(waiting).toLowerCase()} ${waiting === 1 ? "is" : "are"} waiting`);
  if (parts.length === 0) return `${plural(statuses.length, "project")}, all quiet.`;
  const sentence = parts.join(", ");
  return `${sentence.charAt(0).toUpperCase()}${sentence.slice(1)}.`;
}
