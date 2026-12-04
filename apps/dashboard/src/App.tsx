import { useEffect, useMemo, useRef, useState, type ReactElement } from "react";

import type { Overview } from "./api";
import { tileColor, titleCase } from "./format";
import { href, useApi, useRoute, type Route } from "./hooks";
import { Icons } from "./icons";
import { KnowledgeView } from "./views/Knowledge";
import { OverviewView } from "./views/Overview";
import { Projects } from "./views/Projects";
import { RepositoryView } from "./views/Repository";
import { RoadmapView } from "./views/Roadmap";
import { ActivityView, SessionDetail, SessionsView } from "./views/Sessions";
import { SettingsView } from "./views/Settings";
import { TasksView } from "./views/Tasks";

type ProjectTab = Extract<Route, { view: "project" }>["tab"];

const projectNav: { tab: ProjectTab; label: string; icon: () => ReactElement }[] = [
  { tab: "overview", label: "Overview", icon: Icons.overview },
  { tab: "tasks", label: "Tasks", icon: Icons.tasks },
  { tab: "roadmap", label: "Roadmap", icon: Icons.roadmap },
  { tab: "repository", label: "Repository", icon: Icons.branch },
  { tab: "knowledge", label: "Knowledge", icon: Icons.library },
  { tab: "sessions", label: "Sessions", icon: Icons.terminal },
];

function Logo() {
  return (
    <span className="mark" aria-hidden="true">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        <path d="M3 4.5l3.5 3.5L3 11.5M8.5 12h4.5" />
      </svg>
    </span>
  );
}

interface PaletteItem {
  label: string;
  hint: string;
  target: string;
}

function Palette({ items, onClose }: { items: PaletteItem[]; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => input.current?.focus(), []);
  const filtered = items.filter((item) => `${item.label} ${item.hint}`.toLowerCase().includes(query.toLowerCase())).slice(0, 30);
  const go = (item: PaletteItem | undefined) => {
    if (!item) return;
    window.location.hash = item.target;
    onClose();
  };
  return (
    <div className="palette-backdrop" role="presentation" onClick={onClose}>
      <div className="palette" role="dialog" aria-label="Go to" onClick={(event) => event.stopPropagation()}>
        <input
          ref={input}
          value={query}
          placeholder="Go to a project or view"
          aria-label="Go to a project or view"
          onChange={(event) => {
            setQuery(event.target.value);
            setIndex(0);
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape") onClose();
            if (event.key === "ArrowDown") setIndex((i) => Math.min(i + 1, filtered.length - 1));
            if (event.key === "ArrowUp") setIndex((i) => Math.max(i - 1, 0));
            if (event.key === "Enter") go(filtered[index]);
          }}
        />
        <ul role="listbox">
          {filtered.map((item, i) => (
            <li key={item.target}>
              <button type="button" aria-selected={i === index} onMouseEnter={() => setIndex(i)} onClick={() => go(item)}>
                <span>{item.label}</span>
                <span>{item.hint}</span>
              </button>
            </li>
          ))}
          {filtered.length === 0 ? <li className="more">No matches</li> : null}
        </ul>
      </div>
    </div>
  );
}

function Sidebar({ route, overview, onSearch }: { route: Route; overview: Overview | null; onSearch: () => void }) {
  const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);
  const shortcut = isMac ? "⌘K" : "Ctrl K";
  const search = (
    <button type="button" className="search-trigger" onClick={onSearch}>
      <Icons.search /> Search <kbd>{shortcut}</kbd>
    </button>
  );
  if (route.view === "project") {
    const project = overview?.projects.find((p) => p.slug === route.slug);
    const archived = overview?.archived.find((p) => p.slug === route.slug);
    return (
      <nav className="sidebar" aria-label="Project">
        <a className="back" href="#/projects">
          <Icons.back /> All projects
        </a>
        <div className="project-head">
          <span className={`tile ${tileColor(route.slug)}`} aria-hidden="true">
            {(project?.name ?? archived?.name ?? route.slug).charAt(0).toUpperCase()}
          </span>
          <div>
            <strong>{project?.name ?? archived?.name ?? route.slug}</strong>
            <span>{project ? `${titleCase(project.mode)} · ${titleCase(project.level)}` : archived ? "Archived" : ""}</span>
          </div>
        </div>
        {search}
        <div className="nav">
          {projectNav.map((item) => (
            <a key={item.tab} href={href({ view: "project", slug: route.slug, tab: item.tab })} aria-current={route.tab === item.tab ? "page" : undefined}>
              <item.icon />
              {item.label}
              {item.tab === "sessions" && project && project.tasks.running > 0 ? <span className="count">{project.tasks.running}</span> : null}
            </a>
          ))}
        </div>
        <div className="nav sidebar-foot">
          <a href="#/settings">
            <Icons.settings /> Settings
          </a>
        </div>
      </nav>
    );
  }
  const current = route.view === "session" ? "sessions" : route.view;
  return (
    <nav className="sidebar" aria-label="Main">
      <div className="brand">
        <Logo /> Agent Runner
      </div>
      {search}
      <div className="nav">
        <a href="#/projects" aria-current={current === "projects" ? "page" : undefined}>
          <Icons.folder /> Projects
        </a>
        <a href="#/activity" aria-current={current === "activity" ? "page" : undefined}>
          <Icons.activity /> Activity
        </a>
        <a href="#/sessions" aria-current={current === "sessions" ? "page" : undefined}>
          <Icons.terminal /> Sessions
          {overview && overview.active_sessions > 0 ? <span className="count">{overview.active_sessions}</span> : null}
        </a>
      </div>
      <div className="nav sidebar-foot">
        <a href="#/settings" aria-current={current === "settings" ? "page" : undefined}>
          <Icons.settings /> Settings
        </a>
      </div>
    </nav>
  );
}

function Content({ route }: { route: Route }) {
  switch (route.view) {
    case "projects":
      return <Projects />;
    case "activity":
      return <ActivityView />;
    case "sessions":
      return <SessionsView />;
    case "session":
      return <SessionDetail id={route.id} />;
    case "settings":
      return <SettingsView />;
    case "project":
      switch (route.tab) {
        case "tasks":
          return <TasksView slug={route.slug} item={route.item} />;
        case "roadmap":
          return <RoadmapView slug={route.slug} />;
        case "repository":
          return <RepositoryView slug={route.slug} />;
        case "knowledge":
          return <KnowledgeView slug={route.slug} item={route.item} />;
        case "sessions":
          return <SessionsView project={route.slug} />;
        default:
          return <OverviewView slug={route.slug} />;
      }
  }
}

export function App() {
  const route = useRoute();
  const { data: overview } = useApi<Overview>("/overview");
  const [palette, setPalette] = useState(false);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setPalette((open) => !open);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  useEffect(() => {
    const title = route.view === "project" ? `${overview?.projects.find((p) => p.slug === route.slug)?.name ?? route.slug} · ${route.tab}` : route.view;
    document.title = `${title.charAt(0).toUpperCase()}${title.slice(1)} · Agent Runner`;
  }, [route, overview]);
  const items = useMemo<PaletteItem[]>(() => {
    const global: PaletteItem[] = [
      { label: "Projects", hint: "View", target: "#/projects" },
      { label: "Activity", hint: "View", target: "#/activity" },
      { label: "Sessions", hint: "View", target: "#/sessions" },
      { label: "Settings", hint: "View", target: "#/settings" },
    ];
    const projects = (overview?.projects ?? []).flatMap((project) =>
      projectNav.map((item) => ({ label: item.tab === "overview" ? project.name : `${project.name} · ${item.label}`, hint: item.tab === "overview" ? project.status.replace("_", " ") : "", target: href({ view: "project", slug: project.slug, tab: item.tab }) })),
    );
    return [...global, ...projects];
  }, [overview]);
  return (
    <div className="shell">
      <Sidebar route={route} overview={overview} onSearch={() => setPalette(true)} />
      <main className="content">
        <Content route={route} />
      </main>
      {palette ? <Palette items={items} onClose={() => setPalette(false)} /> : null}
    </div>
  );
}
