import { useEffect, useState } from "react";

import { CliCommand, Failure, Loading, PageHead, Section, Tabs } from "../components";
import { relative } from "../format";
import { useApi } from "../hooks";

interface SettingsResponse {
  version: string;
  data_dir: string;
  config_file: string;
  default_provider: string | null;
  providers: string[];
  runs: { max_iterations: number; session_timeout_minutes: number; allow_provider_fallback: boolean; auto_resume_after_restart: boolean };
  workspaces: { path: string; name: string; last_scanned_at: string | null }[];
  daemon: { running: boolean; state: { pid: number; started_at: string } | null };
}

type Theme = "system" | "light" | "dark";

export function applyTheme(theme: Theme) {
  if (theme === "system") document.documentElement.removeAttribute("data-theme");
  else document.documentElement.setAttribute("data-theme", theme);
}

export function storedTheme(): Theme {
  const value = window.localStorage.getItem("agent-runner-theme");
  return value === "light" || value === "dark" ? value : "system";
}

export function SettingsView() {
  const { data, error, loading } = useApi<SettingsResponse>("/settings");
  const [theme, setTheme] = useState<Theme>(storedTheme);
  useEffect(() => {
    applyTheme(theme);
    window.localStorage.setItem("agent-runner-theme", theme);
  }, [theme]);
  return (
    <div className="page">
      <PageHead title="Settings" lede="Appearance here; everything else lives in your config file and the CLI." />
      <Section title="Appearance">
        <Tabs<Theme> value={theme} onChange={setTheme} options={[{ value: "system", label: "System" }, { value: "light", label: "Light" }, { value: "dark", label: "Dark" }]} />
      </Section>
      {error ? <Failure error={error} /> : null}
      {loading && !data ? <Loading /> : null}
      {data ? (
        <>
          <Section title="Background daemon">
            <p className="more">
              {data.daemon.running && data.daemon.state ? `Running since ${relative(data.daemon.state.started_at)} (pid ${data.daemon.state.pid}). It resumes waiting runs and keeps indexes fresh.` : "Not running. Waiting runs resume once it starts."}
            </p>
            {!data.daemon.running ? <CliCommand command="agent-runner daemon start" /> : null}
          </Section>
          <Section title="Agents">
            <dl className="kv">
              <dt>Default provider</dt>
              <dd>{data.default_provider ?? "Not set (chosen per run)"}</dd>
              <dt>Configured overrides</dt>
              <dd>{data.providers.length ? data.providers.join(", ") : "None"}</dd>
              <dt>Session timeout</dt>
              <dd>{data.runs.session_timeout_minutes} min</dd>
              <dt>Max sessions per run</dt>
              <dd>{data.runs.max_iterations}</dd>
              <dt>Provider fallback</dt>
              <dd>{data.runs.allow_provider_fallback ? "Allowed" : "Off"}</dd>
              <dt>Resume after restart</dt>
              <dd>{data.runs.auto_resume_after_restart ? "Automatic" : "Manual (`agent-runner resume`)"}</dd>
            </dl>
            <CliCommand command="agent-runner provider list" />
          </Section>
          <Section title="Workspaces" count={data.workspaces.length}>
            <ul className="rows">
              {data.workspaces.map((workspace) => (
                <li key={workspace.path} className="row">
                  <span className="main">
                    <span className="title">{workspace.name}</span>
                    <span className="sub mono">{workspace.path}</span>
                  </span>
                  <span className="meta">{workspace.last_scanned_at ? `scanned ${relative(workspace.last_scanned_at)}` : "never scanned"}</span>
                </li>
              ))}
            </ul>
          </Section>
          <Section title="Local data">
            <dl className="kv">
              <dt>Version</dt>
              <dd>{data.version}</dd>
              <dt>Data directory</dt>
              <dd className="mono">{data.data_dir}</dd>
              <dt>Config file</dt>
              <dd className="mono">{data.config_file}</dd>
            </dl>
            <p className="more">Everything stays on this computer. Back it up with the CLI:</p>
            <CliCommand command="agent-runner data backup" />
          </Section>
        </>
      ) : null}
    </div>
  );
}
