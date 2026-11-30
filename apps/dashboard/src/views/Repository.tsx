import { useState, type ReactElement } from "react";

import { CliCommand, Empty, Failure, Loading, PageHead, Section, Tabs } from "../components";
import { plural, relative } from "../format";
import { useApi } from "../hooks";
import { Icons, StatusIcon } from "../icons";

interface Change {
  path: string;
  index: string;
  worktree: string;
}

interface RepositoryEntry {
  path: string;
  remote: string | null;
  status: { branch: string | null; ahead: number; behind: number; changes: Change[] } | null;
  commits: { sha: string; short_sha: string; author: string; timestamp: number; subject: string }[];
  branches: { name: string; current: boolean; upstream: string | null }[];
}

interface Cached {
  data: unknown;
  fetched_at: string;
}

interface RepositoryResponse {
  repositories: RepositoryEntry[];
  github: Record<string, Cached>;
  github_repository: string | null;
}

interface GithubItem {
  number?: number;
  title?: string;
  state?: string;
  isDraft?: boolean;
  url?: string;
  updatedAt?: string;
  reviewDecision?: string;
  workflowName?: string;
  status?: string;
  conclusion?: string;
  headBranch?: string;
  createdAt?: string;
}

function items(cached: Cached | undefined): GithubItem[] {
  return Array.isArray(cached?.data) ? (cached?.data as GithubItem[]) : [];
}

function ExternalRow({ item, meta, icon }: { item: GithubItem; meta: string; icon: ReactElement }) {
  const url = item.url && item.url.startsWith("https://github.com/") ? item.url : undefined;
  const content = (
    <>
      {icon}
      <span className="main title">{item.title ?? item.workflowName}</span>
      <span className="meta">{meta}</span>
    </>
  );
  return <li>{url ? <a className="row clickable" href={url} target="_blank" rel="noopener noreferrer">{content}</a> : <div className="row">{content}</div>}</li>;
}

export function RepositoryView({ slug }: { slug: string }) {
  const { data, error, loading } = useApi<RepositoryResponse>(`/projects/${encodeURIComponent(slug)}/repository`);
  const [tab, setTab] = useState<"overview" | "issues">("overview");
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  if (!data) return null;
  const primary = data.repositories[0];
  const prs = items(data.github.pull_requests).filter((pr) => pr.state === "OPEN");
  const issues = items(data.github.issues).filter((issue) => issue.state === "OPEN");
  const runs = items(data.github.runs);
  const lastMain = runs.find((run) => run.headBranch === "main" || run.headBranch === "master");
  const lede = primary
    ? `${primary.path === "." ? "This repository" : primary.path}${data.repositories.length > 1 ? ` and ${plural(data.repositories.length - 1, "other")}` : ""}.${lastMain ? ` ${lastMain.headBranch} ${lastMain.conclusion === "success" ? "passes its checks" : lastMain.conclusion === "failure" ? "has failing checks" : "is being checked"}.` : ""}`
    : "No git repository found.";
  const action = data.github_repository ? (
    <a className="button" href={`https://github.com/${data.github_repository}`} target="_blank" rel="noopener noreferrer">
      Open on GitHub
    </a>
  ) : undefined;
  if (data.repositories.length === 0) {
    return (
      <div className="page">
        <PageHead title="Repository" lede={lede} />
        <Empty title="No git repository">
          <p>Agent Runner works without git, but repository history and change tracking need one.</p>
          <CliCommand command="git init -b main" />
        </Empty>
      </div>
    );
  }
  const synced = data.github.pull_requests?.fetched_at ?? data.github.issues?.fetched_at;
  return (
    <div className="page">
      <PageHead title="Repository" lede={lede} action={action} />
      <Tabs value={tab} onChange={setTab} options={[{ value: "overview", label: "Overview" }, { value: "issues", label: "Issues and CI" }]} />
      {tab === "overview" ? (
        <>
          {data.github_repository ? (
            <Section title="Open pull requests" count={prs.length} action={synced ? <span className="meta">synced {relative(synced)}</span> : undefined}>
              {synced ? (
                prs.length === 0 ? <p className="more">No open pull requests.</p> : <ul className="rows">{prs.map((pr) => <ExternalRow key={pr.number} item={pr} icon={<Icons.pr />} meta={pr.isDraft ? "Draft" : pr.reviewDecision === "APPROVED" ? "Approved" : relative(pr.updatedAt)} />)}</ul>
              ) : (
                <div className="more">
                  GitHub data has not been fetched yet. <CliCommand command={`agent-runner -p ${slug} github sync`} />
                </div>
              )}
            </Section>
          ) : null}
          {data.repositories.map((repository) => (
            <div key={repository.path}>
              <Section title={data.repositories.length > 1 ? `Recent commits · ${repository.path}` : "Recent commits"}>
                <ul className="rows">
                  {repository.commits.map((commit) => (
                    <li key={commit.sha} className="row">
                      <Icons.commit />
                      <span className="main title">{commit.subject}</span>
                      <span className="side">{commit.author}</span>
                      <span className="meta">{relative(new Date(commit.timestamp * 1000).toISOString())}</span>
                    </li>
                  ))}
                </ul>
              </Section>
              <Section title="Working tree" action={repository.status ? <span className="meta">{repository.status.branch ?? "detached"} · {repository.status.ahead} ahead, {repository.status.behind} behind</span> : undefined}>
                {repository.status && repository.status.changes.length > 0 ? (
                  <ul className="rows">
                    {repository.status.changes.slice(0, 20).map((change) => (
                      <li key={change.path} className="row">
                        <span className="key">{`${change.index}${change.worktree}`.replace(/\./g, " ")}</span>
                        <span className="main mono">{change.path}</span>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="more">No uncommitted changes.</p>
                )}
              </Section>
              <Section title="Branches" count={repository.branches.length}>
                <ul className="rows">
                  {repository.branches.slice(0, 12).map((branch) => (
                    <li key={branch.name} className="row">
                      <Icons.branch />
                      <span className="main mono">{branch.name}</span>
                      <span className="meta">{branch.current ? "current" : branch.upstream ?? ""}</span>
                    </li>
                  ))}
                </ul>
              </Section>
            </div>
          ))}
        </>
      ) : (
        <>
          <Section title="Open issues" count={issues.length}>
            {issues.length === 0 ? <p className="more">{synced ? "No open issues." : "Run `agent-runner github sync` to load issues."}</p> : <ul className="rows">{issues.map((issue) => <ExternalRow key={issue.number} item={issue} icon={<StatusIcon state="pending" />} meta={`#${issue.number} · ${relative(issue.updatedAt)}`} />)}</ul>}
          </Section>
          <Section title="Workflow runs" count={runs.length}>
            <ul className="rows">
              {runs.slice(0, 15).map((run, index) => (
                <ExternalRow
                  key={index}
                  item={run}
                  icon={<StatusIcon state={run.conclusion === "success" ? "completed" : run.conclusion === "failure" ? "failed" : run.status === "completed" ? "pending" : "running"} />}
                  meta={`${run.headBranch ?? ""} · ${relative(run.createdAt)}`}
                />
              ))}
            </ul>
          </Section>
        </>
      )}
    </div>
  );
}
