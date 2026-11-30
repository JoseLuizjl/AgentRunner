import { useState } from "react";

import type { Overview } from "../api";
import { CliAction, CliCommand, Empty, Failure, Loading, PageHead, ProjectStatusLabel } from "../components";
import { projectsSentence, tileColor } from "../format";
import { href, useApi } from "../hooks";
import { Icons } from "../icons";

const order = ["needs_you", "working", "waiting", "quiet", "paused", "missing"];

export function Projects() {
  const { data, error, loading } = useApi<Overview>("/overview");
  const [query, setQuery] = useState("");
  const projects = [...(data?.projects ?? [])].sort((a, b) => order.indexOf(a.status) - order.indexOf(b.status));
  const needle = query.trim().toLowerCase();
  const visible = projects.filter(
    (project) => !needle || [project.name, project.slug, project.description ?? "", project.stack.join(" ")].join(" ").toLowerCase().includes(needle),
  );
  return (
    <div className="page">
      <PageHead
        title="Projects"
        lede={data ? projectsSentence(projects.map((p) => p.status)) : undefined}
        action={<CliAction label="Add project" command="agent-runner project add <path>" explanation="Projects are registered from the terminal. Point it at a project folder, or register a whole workspace with `agent-runner workspace add <path>`." />}
      />
      {error ? <Failure error={error} /> : null}
      {loading && !data ? <Loading /> : null}
      {data && projects.length === 0 ? (
        <Empty title="No projects yet">
          <p>Register a project or a folder of projects from your terminal.</p>
          <CliCommand command="agent-runner workspace add <path>" />
        </Empty>
      ) : null}
      {projects.length > 0 ? (
        <>
          <label className="input">
            <Icons.search />
            <input type="search" placeholder="Search projects" value={query} onChange={(event) => setQuery(event.target.value)} aria-label="Search projects" />
          </label>
          <ul className="rows">
            {visible.map((project) => (
              <li key={project.slug}>
                <a className="row tall clickable" href={href({ view: "project", slug: project.slug, tab: "overview" })}>
                  <span className={`tile ${tileColor(project.slug)}`} aria-hidden="true">
                    {project.name.charAt(0).toUpperCase()}
                  </span>
                  <span className="main">
                    <span className="title">{project.name}</span>
                    <span className="sub">{project.sentence}</span>
                  </span>
                  <span className="progress-cell">
                    <progress value={project.progress.done} max={Math.max(project.progress.total, 1)} aria-label={`${project.progress.done} of ${project.progress.total} ${project.progress.unit}`} />
                    <span>
                      {project.progress.done} of {project.progress.total} {project.progress.unit}
                    </span>
                  </span>
                  <span className="side">
                    <ProjectStatusLabel status={project.status} />
                  </span>
                </a>
              </li>
            ))}
          </ul>
          {visible.length === 0 ? <p className="more">No project matches “{query}”.</p> : null}
        </>
      ) : null}
    </div>
  );
}
