use crate::app::App;
use crate::cli::{DaemonCommand, IntegrationCommand};
use crate::commands::{daemon, doctor, integration};
use crate::error::{CliError, CliResult};

pub fn run(
    app: &mut App,
    provider: Option<String>,
    integrations: Vec<String>,
    autostart: bool,
    yes: bool,
) -> CliResult {
    doctor::run(app)?;
    if let Some(provider) = provider {
        agent_runner_providers::resolve(&provider, &app.config)
            .map_err(|error| CliError::unavailable(error.to_string()))?;
        if yes {
            let mut config = app.config.clone();
            config.default_provider = Some(provider.clone());
            config.save(&app.paths.config_file())?;
            app.config = config;
            app.out.progress(&format!(
                "Set the default provider to {provider} in {}",
                app.paths.config_file().display()
            ));
        } else {
            app.out.progress(&format!(
                "Would set the default provider to {provider} in {}",
                app.paths.config_file().display()
            ));
        }
    }
    for provider in integrations {
        integration::run(
            app,
            IntegrationCommand::Install {
                provider,
                yes,
                no_hooks: false,
            },
        )?;
    }
    if autostart {
        daemon::run_command(app, DaemonCommand::Install { yes })?;
    }
    if !yes {
        app.out
            .progress("Nothing was changed. Run the same command with --yes to apply it.");
    }
    Ok(())
}
