import { useEffect, useState } from "react";

import { CliAction, Failure, Loading, PageHead, Section, Tabs } from "../components";
import { relative, titleCase } from "../format";
import { href, useApi } from "../hooks";
import { Icons } from "../icons";
import { Markdown } from "../markdown";

interface DocumentEntry {
  path: string;
  title: string | null;
  kind: string;
  modified_at: string | null;
}

interface MemoryEntry {
  id: number;
  kind: string;
  title: string;
  body: string;
  stale: boolean;
  updated_at: string;
}

interface PromptEntry {
  id: number;
  name: string;
  category: string;
  latest_version: number;
  created_at: string;
}

interface KnowledgeResponse {
  start_here: DocumentEntry[];
  documents: DocumentEntry[];
  memories: MemoryEntry[];
  prompts: PromptEntry[];
}

type Loading = "at_start" | "in_directory" | "not_loaded" | "undocumented";

interface InstructionEntry {
  path: string;
  size_bytes: number;
  loading: Loading;
  reason: string;
  same_as: string | null;
  pointed_to: boolean;
}

interface SkillEntry {
  path: string;
  title: string | null;
  loading: Loading;
  reason: string;
}

interface InstructionDifference {
  directory: string;
  files: string[];
}

interface InstructionsResponse {
  provider: string;
  providers: string[];
  report: {
    provider: string;
    context: "minimal" | "standard";
    files: InstructionEntry[];
    skills: SkillEntry[];
    contributing: string[];
    differences: InstructionDifference[];
    user_files: string[];
    prompt_pointer: string | null;
  };
}

export function differenceText(difference: InstructionDifference): string {
  const place = difference.directory === "" ? "the project root" : `${difference.directory}/`;
  return `${difference.files.join(" and ")} differ in ${place}, so Codex and Claude Code get different instructions there.`;
}

export function loadingLabel(loading: Loading): string {
  switch (loading) {
    case "at_start":
      return "Read at start";
    case "in_directory":
      return "Read in its directory";
    case "not_loaded":
      return "Not read";
    case "undocumented":
      return "Undocumented";
  }
}

export function pointerSummary(report: InstructionsResponse["report"]): string {
  if (report.prompt_pointer) return report.prompt_pointer;
  if (report.context === "minimal") return "Nothing: the context level is minimal.";
  if (report.files.length === 0) return "Nothing: the project has no instruction files.";
  return "Nothing: the agent reads every instruction file that applies on its own.";
}

function InstructionsSection({ slug }: { slug: string }) {
  const [provider, setProvider] = useState<string | null>(null);
  const path = `/projects/${encodeURIComponent(slug)}/instructions${provider ? `?provider=${encodeURIComponent(provider)}` : ""}`;
  const { data, error } = useApi<InstructionsResponse>(path);
  if (error) return <Failure error={error} />;
  if (!data) return <Loading />;
  const { report } = data;
  return (
    <Section
      title="Agent instructions"
      count={report.files.length}
      action={
        <label className="select">
          <span>As seen by</span>
          <select value={data.provider} onChange={(event) => setProvider(event.target.value)}>
            {data.providers.map((name) => (
              <option key={name} value={name}>
                {titleCase(name)}
              </option>
            ))}
          </select>
        </label>
      }
    >
      <ul className="rows">
        {report.files.map((file) => (
          <li key={file.path}>
            <a className="row tall clickable" href={href({ view: "project", slug, tab: "knowledge", item: file.path })}>
              <span className="main">
                <span className="title mono">{file.path}</span>
                <span className="sub">
                  {file.reason}
                  {file.same_as ? `. Same content as ${file.same_as}.` : ""}
                </span>
              </span>
              <span className={`side ${file.loading === "at_start" || file.loading === "in_directory" ? "tone-accent" : ""}`}>{loadingLabel(file.loading)}</span>
            </a>
          </li>
        ))}
      </ul>
      {report.files.length === 0 ? <p className="note">No AGENTS.md, CLAUDE.md or other agent instruction files in this project.</p> : null}
      {report.differences.map((difference) => (
        <p key={difference.files.join()} className="note tone-progress">
          {differenceText(difference)}
        </p>
      ))}
      {report.skills.length > 0 ? (
        <>
          <h3 className="subhead">Skills</h3>
          <ul className="rows">
            {report.skills.map((skill) => (
              <li key={skill.path}>
                <a className="row tall clickable" href={href({ view: "project", slug, tab: "knowledge", item: skill.path })}>
                  <span className="main">
                    <span className="title mono">{skill.path}</span>
                    <span className="sub">{skill.reason}</span>
                  </span>
                  <span className={`side ${skill.loading === "at_start" || skill.loading === "in_directory" ? "tone-accent" : ""}`}>{loadingLabel(skill.loading)}</span>
                </a>
              </li>
            ))}
          </ul>
        </>
      ) : null}
      {report.contributing.length > 0 ? <p className="note">Contributing guides, which no agent reads on its own: {report.contributing.join(", ")}</p> : null}
      {report.user_files.length > 0 ? <p className="note">Also read in every project: {report.user_files.join(", ")}</p> : null}
      <p className="note">Agent Runner adds to task prompts: {pointerSummary(report)}</p>
    </Section>
  );
}

interface SearchResponse {
  results: { reference: string; kind: string; title: string; snippet: string }[];
}

type Tab = "all" | "documents" | "instructions" | "memory" | "prompts";

function DocumentRow({ slug, document }: { slug: string; document: DocumentEntry }) {
  return (
    <li>
      <a className="row clickable" href={href({ view: "project", slug, tab: "knowledge", item: document.path })}>
        <Icons.doc />
        <span className="main title">{document.kind === "instructions" ? `${document.path}, instructions for agents` : document.title && document.title !== document.path ? `${document.title} · ${document.path}` : document.path}</span>
        <span className="side">{titleCase(document.kind)}</span>
        <span className="meta">{relative(document.modified_at)}</span>
      </a>
    </li>
  );
}

function DocumentView({ slug, path }: { slug: string; path: string }) {
  const { data, error, loading } = useApi<{ path: string; body: string; kind: string; truncated: boolean }>(`/projects/${encodeURIComponent(slug)}/document?path=${encodeURIComponent(path)}`);
  return (
    <div className="page">
      <a className="back" href={href({ view: "project", slug, tab: "knowledge" })}>
        <Icons.back /> Knowledge
      </a>
      <PageHead title={path} lede={data ? titleCase(data.kind) : undefined} />
      {error ? <Failure error={error} /> : null}
      {loading && !data ? <Loading /> : null}
      {data ? (path.toLowerCase().endsWith(".md") || path.toLowerCase().endsWith(".mdx") ? <Markdown source={data.body} /> : <pre className="doc mono">{data.body}</pre>) : null}
      {data?.truncated ? <p className="more">This document is long; only the beginning is shown.</p> : null}
    </div>
  );
}

export function KnowledgeView({ slug, item }: { slug: string; item?: string }) {
  const [tab, setTab] = useState<Tab>("all");
  const [query, setQuery] = useState("");
  const [debounced, setDebounced] = useState("");
  useEffect(() => {
    const timer = window.setTimeout(() => setDebounced(query.trim()), 250);
    return () => window.clearTimeout(timer);
  }, [query]);
  const base = `/projects/${encodeURIComponent(slug)}/knowledge`;
  const { data, error, loading } = useApi<KnowledgeResponse>(item ? null : base);
  const search = useApi<SearchResponse>(item || !debounced ? null : `${base}?q=${encodeURIComponent(debounced)}`);
  if (item) return <DocumentView slug={slug} path={item} />;
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  if (!data) return null;
  const others = data.documents.filter((document) => !data.start_here.some((start) => start.path === document.path));
  return (
    <div className="page">
      <PageHead
        title="Knowledge"
        lede="Documents, agent instructions, memory and prompts."
        action={<CliAction label="New note" command={`agent-runner -p ${slug} memory add "<title>" -b "<what to remember>" -k semantic`} explanation="Notes are stored as project memory. Agents find them through context search." />}
      />
      <label className="input full">
        <Icons.search />
        <input type="search" placeholder="Search everything this project knows" value={query} onChange={(event) => setQuery(event.target.value)} aria-label="Search knowledge" />
      </label>
      {debounced ? (
        <Section title="Results" count={search.data?.results.length}>
          {search.loading && !search.data ? <Loading /> : null}
          <ul className="rows">
            {(search.data?.results ?? []).map((result) => {
              const document = result.reference.startsWith("doc:") ? result.reference.slice(4) : null;
              const task = result.reference.startsWith("task:") ? result.reference.slice(5) : null;
              const target = document ? href({ view: "project", slug, tab: "knowledge", item: document }) : task ? href({ view: "project", slug, tab: "tasks", item: task }) : undefined;
              const body = (
                <>
                  <span className="main">
                    <span className="title">{result.title}</span>
                    <span className="sub">{result.snippet}</span>
                  </span>
                  <span className="side">{titleCase(result.kind.split("/")[0] ?? result.kind)}</span>
                </>
              );
              return <li key={result.reference}>{target ? <a className="row clickable" href={target}>{body}</a> : <div className="row">{body}</div>}</li>;
            })}
          </ul>
          {search.data && search.data.results.length === 0 ? <p className="more">Nothing matched “{debounced}”.</p> : null}
        </Section>
      ) : (
        <>
          <Tabs<Tab> value={tab} onChange={setTab} options={[{ value: "all", label: "All" }, { value: "documents", label: "Documents" }, { value: "instructions", label: "Instructions" }, { value: "memory", label: "Memory" }, { value: "prompts", label: "Prompts" }]} />
          {(tab === "all" || tab === "documents") && data.start_here.length > 0 ? (
            <Section title="Start here">
              <ul className="rows">{data.start_here.map((document) => <DocumentRow key={document.path} slug={slug} document={document} />)}</ul>
            </Section>
          ) : null}
          {tab === "all" || tab === "instructions" ? <InstructionsSection slug={slug} /> : null}
          {(tab === "all" || tab === "memory") && data.memories.length > 0 ? (
            <Section title="Memory" count={data.memories.length}>
              <ul className="rows">
                {data.memories.slice(0, tab === "all" ? 8 : 50).map((memory) => (
                  <li key={memory.id} className="row">
                    <Icons.memory />
                    <span className="main">
                      <span className="title">{memory.title}</span>
                      <span className="sub">{memory.body.slice(0, 180)}</span>
                    </span>
                    <span className="side">{memory.stale ? "Stale" : titleCase(memory.kind)}</span>
                    <span className="meta">{relative(memory.updated_at)}</span>
                  </li>
                ))}
              </ul>
            </Section>
          ) : null}
          {(tab === "all" || tab === "prompts") && data.prompts.length > 0 ? (
            <Section title="Prompts" count={data.prompts.length}>
              <ul className="rows">
                {data.prompts.map((prompt) => (
                  <li key={prompt.id} className="row">
                    <Icons.prompt />
                    <span className="main title">
                      {prompt.name}, version {prompt.latest_version}
                    </span>
                    <span className="side">{titleCase(prompt.category)}</span>
                    <span className="meta">{relative(prompt.created_at)}</span>
                  </li>
                ))}
              </ul>
            </Section>
          ) : null}
          {(tab === "all" || tab === "documents") && others.length > 0 ? (
            <Section title="Documents" count={others.length}>
              <ul className="rows">{others.slice(0, tab === "all" ? 12 : 500).map((document) => <DocumentRow key={document.path} slug={slug} document={document} />)}</ul>
            </Section>
          ) : null}
        </>
      )}
    </div>
  );
}
