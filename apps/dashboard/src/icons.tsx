import type { ReactNode } from "react";

function Svg({ children, size = 16 }: { children: ReactNode; size?: number }) {
  return (
    <svg className="icon" width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {children}
    </svg>
  );
}

export const Icons = {
  folder: () => <Svg><path d="M2 4.5c0-.6.4-1 1-1h3l1.5 1.5H13c.6 0 1 .4 1 1V12c0 .6-.4 1-1 1H3c-.6 0-1-.4-1-1z" /></Svg>,
  activity: () => <Svg><path d="M1.5 8h3l2-4.5 3 9 2-4.5h3" /></Svg>,
  terminal: () => <Svg><rect x="1.5" y="2.5" width="13" height="11" rx="1.5" /><path d="M4.5 6l2 2-2 2M8 10.5h3.5" /></Svg>,
  settings: () => <Svg><path d="M2 5h7M12 5h2M2 11h2M7 11h7" /><circle cx="10.5" cy="5" r="1.5" /><circle cx="5.5" cy="11" r="1.5" /></Svg>,
  overview: () => <Svg><rect x="2" y="2.5" width="12" height="11" rx="1.5" /><path d="M2 6.5h12" /></Svg>,
  tasks: () => <Svg><path d="M2 4l1.2 1.2L5.5 3M7.5 4.2H14M2 10l1.2 1.2L5.5 9M7.5 10.2H14" /></Svg>,
  roadmap: () => <Svg><circle cx="4" cy="4" r="1.8" /><circle cx="12" cy="12" r="1.8" /><path d="M5.8 4H10a2 2 0 010 4H6a2 2 0 000 4h4.2" /></Svg>,
  branch: () => <Svg><circle cx="4.5" cy="3.5" r="1.5" /><circle cx="4.5" cy="12.5" r="1.5" /><circle cx="11.5" cy="5.5" r="1.5" /><path d="M4.5 5v6M11.5 7c0 2.5-3 3-6.2 4.3" /></Svg>,
  library: () => <Svg><path d="M3 2.5v11M6 2.5v11M9 3l3.5 10.5" /></Svg>,
  search: () => <Svg size={14}><circle cx="7" cy="7" r="4.5" /><path d="M10.5 10.5L14 14" /></Svg>,
  back: () => <Svg size={14}><path d="M10 3L5 8l5 5" /></Svg>,
  chevron: ({ open }: { open?: boolean }) => <Svg size={14}>{open ? <path d="M3.5 6l4.5 4.5L12.5 6" /> : <path d="M6 3.5l4.5 4.5L6 12.5" />}</Svg>,
  doc: () => <Svg><path d="M4 1.5h5l3 3v10H4z" /><path d="M9 1.5v3h3" /></Svg>,
  link: () => <Svg><path d="M7 9a2.5 2.5 0 003.5 0l2-2A2.5 2.5 0 009 3.5l-.7.7M9 7a2.5 2.5 0 00-3.5 0l-2 2A2.5 2.5 0 007 12.5l.7-.7" /></Svg>,
  pr: () => <Svg><circle cx="4" cy="3.5" r="1.5" /><circle cx="4" cy="12.5" r="1.5" /><circle cx="12" cy="12.5" r="1.5" /><path d="M4 5v6M12 11V6a1.5 1.5 0 00-1.5-1.5H8M9.5 3L8 4.5 9.5 6" /></Svg>,
  commit: () => <Svg><circle cx="8" cy="8" r="2.5" /><path d="M1.5 8h4M10.5 8h4" /></Svg>,
  memory: () => <Svg><path d="M3 2.5v11M6 2.5v11M9 3l3.5 10.5" /></Svg>,
  prompt: () => <Svg><rect x="1.5" y="2.5" width="13" height="11" rx="1.5" /><path d="M4.5 6l2 2-2 2" /></Svg>,
};

export function StatusIcon({ state }: { state: string }) {
  switch (state) {
    case "completed":
    case "done":
    case "verified":
    case "succeeded":
      return (
        <svg className="icon tone-accent" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="8" cy="8" r="6.5" fill="currentColor" />
          <path d="M5 8.2l2 2 4-4.2" stroke="var(--bg)" strokeWidth="1.6" fill="none" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "blocked":
    case "failed":
    case "needs_you":
    case "blocked_by_dependency":
      return (
        <svg className="icon tone-blocked" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="8" cy="8" r="6.5" fill="currentColor" />
          <path d="M5 8h6" stroke="var(--bg)" strokeWidth="1.8" strokeLinecap="round" />
        </svg>
      );
    case "running":
    case "verifying":
    case "retrying":
    case "working":
    case "in_progress":
      return (
        <svg className="icon tone-progress" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="8" cy="8" r="6" stroke="currentColor" strokeWidth="1.5" fill="none" />
          <path d="M8 3.5a4.5 4.5 0 010 9z" fill="currentColor" />
        </svg>
      );
    case "waiting":
    case "cooling_down":
      return (
        <svg className="icon" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="8" cy="8" r="6" stroke="currentColor" strokeWidth="1.4" fill="none" />
          <path d="M8 5v3.2l2 1.3" stroke="currentColor" strokeWidth="1.4" fill="none" strokeLinecap="round" />
        </svg>
      );
    default:
      return (
        <svg className="icon" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="8" cy="8" r="6" stroke="var(--line-strong)" strokeWidth="1.4" fill="none" />
        </svg>
      );
  }
}

export function ProviderBadge({ provider }: { provider: string | null | undefined }) {
  const label = (provider ?? "?").slice(0, 2).toLowerCase();
  return (
    <span className="key" title={provider ?? undefined} aria-label={provider ?? "unknown provider"}>
      {label}
    </span>
  );
}
