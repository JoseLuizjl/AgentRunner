use serde_json::json;

use crate::app::App;
use crate::cli::DataCommand;
use crate::error::{CliError, CliResult};

pub fn run(app: &mut App, command: DataCommand) -> CliResult {
    match command {
        DataCommand::Paths => {
            let paths = &app.paths;
            let value = json!({
                "data_dir": paths.data_dir,
                "config_file": paths.config_file(),
                "database": paths.database(),
                "logs": paths.logs_dir(),
                "sessions": paths.sessions_dir(),
                "backups": paths.backups_dir(),
            });
            app.out.emit(&value, |_| {
                format!(
                    "data      {}\nconfig    {}\ndatabase  {}\nlogs      {}\nsessions  {}\nbackups   {}",
                    paths.data_dir.display(),
                    paths.config_file().display(),
                    paths.database().display(),
                    paths.logs_dir().display(),
                    paths.sessions_dir().display(),
                    paths.backups_dir().display()
                )
            });
            Ok(())
        }
        DataCommand::Backup { output } => {
            let destination = match output {
                Some(path) => path,
                None => {
                    let directory = app.paths.backups_dir();
                    std::fs::create_dir_all(&directory)?;
                    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
                    directory.join(format!("agent-runner-{stamp}.db"))
                }
            };
            app.store()?.backup_to(&destination)?;
            app.out.emit(&json!({ "backup": destination }), |style| {
                format!(
                    "{} {}",
                    style.green("Backed up database to"),
                    destination.display()
                )
            });
            Ok(())
        }
        DataCommand::Check => {
            let result = app.store()?.integrity_check()?;
            if result != "ok" {
                return Err(CliError::failure(format!("database integrity check failed: {result}"))
                    .with_hint("restore the latest copy from the backups directory shown by `agent-runner data paths`"));
            }
            let version = app.store()?.schema_version()?;
            app.out.emit(
                &json!({ "integrity": result, "schema_version": version }),
                |_| format!("Database is healthy (schema version {version})"),
            );
            Ok(())
        }
    }
}
