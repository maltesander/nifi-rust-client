//! Runs the parsed command.
//!
//! [`run`] matches on [`Commands`]. Generated resource commands all go
//! through [`dispatch_resource`]. Hand-written commands call into
//! [`crate::porcelain`].

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nifi_rust_client::dynamic::DynamicClient;
use nifi_rust_client::wait::WaitConfig;
use serde_json::Value;

use crate::cli::{Cli, Commands, ConfigCommand, FlowCommand, GlobalArgs, OpsCommand};
use crate::client_factory::{Credentials, ResolvedParams, Target, has_user_info};
use crate::config::{Config, Context};
use crate::dry_run::CliCtx;
use crate::error::CliError;
use crate::output::{self, CliOutput};
use crate::porcelain::{self, token_cache};
use crate::{confirm, generated, wait_wire};

/// The context and server a command works with.
struct Session<'a> {
    globals: &'a GlobalArgs,
    /// Names the token cache file. `default` if there is no context.
    context_name: String,
    context: Option<Context>,
    target: Target,
}

impl<'a> Session<'a> {
    fn new(globals: &'a GlobalArgs) -> Result<Self, CliError> {
        // Warn even on a dry run. The secret was visible as soon as the
        // command started.
        warn_about_visible_secrets(globals);

        let config = load_config(globals)?;
        let context_name = resolve_context_name(config.as_ref(), globals.context.as_deref())?;
        let context = resolve_context(config, globals)?;
        // A context named on the command line beats NIFI_URL.
        let env_url = || env_var("NIFI_URL").filter(|_| globals.context.is_none());
        let url = globals.url.clone().or_else(env_url);
        let target = Target::resolve(url, globals.insecure, context.as_ref())?;
        Ok(Self {
            globals,
            context_name,
            context,
            target,
        })
    }

    fn ctx(&self) -> CliCtx<'_> {
        CliCtx {
            dry_run: self.globals.dry_run,
            yes: self.globals.yes,
            base_url: &self.target.url,
        }
    }

    fn token_file(&self) -> Result<PathBuf, CliError> {
        token_cache::cache_path(&self.context_name)
    }

    fn params(&self) -> Result<ResolvedParams, CliError> {
        let flags = Credentials {
            username: self.globals.username.clone(),
            password: self.globals.password.clone(),
            token: self.globals.token.clone(),
        };
        let mut env = Credentials {
            username: env_var("NIFI_USERNAME"),
            password: env_var("NIFI_PASSWORD"),
            token: env_var("NIFI_TOKEN"),
        };
        if self.globals.context.is_some()
            && let Some(context) = &self.context
        {
            env = env.yield_to(context);
        }
        ResolvedParams::resolve(self.target.clone(), flags, env, self.context.as_ref())
    }

    async fn connect(&self) -> Result<DynamicClient, CliError> {
        let params = self.params()?;
        match self.token_file() {
            Ok(file) => params.connect_with_cache(&file).await,
            // Without a home directory there is no cache, but credentials from
            // the environment still work.
            Err(_) => params.connect().await,
        }
    }

    /// An authenticated client, or an offline one for `--dry-run`, which
    /// needs no credentials.
    async fn client(&self) -> Result<DynamicClient, CliError> {
        if self.globals.dry_run {
            self.target.offline_client()
        } else {
            self.connect().await
        }
    }
}

/// Read an environment variable. An empty one counts as unset, so that
/// `NIFI_TOKEN= nifictl` works.
fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn warn_about_visible_secrets(globals: &GlobalArgs) {
    if globals.password.is_some() {
        eprintln!(
            "warning: --password is visible to other local users via the process list; \
             prefer NIFI_PASSWORD, a context's password_env, or the interactive prompt"
        );
    }
    if globals.token.is_some() {
        eprintln!(
            "warning: --token is visible to other local users via the process list; \
             prefer NIFI_TOKEN, a context's token_env, or `nifictl login`"
        );
    }
}

fn render(result: &CliOutput, globals: &GlobalArgs) -> Result<(), CliError> {
    let format = globals.output.resolve();
    let mut stdout = std::io::stdout();
    if let CliOutput::Text(text) = result
        && stdout.is_terminal()
    {
        let text = CliOutput::Text(output::printable(text).into_owned());
        return Ok(output::render(&text, format, &mut stdout)?);
    }
    Ok(output::render(result, format, &mut stdout)?)
}

/// The `--wait` timeout, or `None` without `--wait`. Call this before
/// sending anything, so that a typo cannot surface after a change was made.
fn wait_timeout(globals: &GlobalArgs) -> Result<Option<Duration>, CliError> {
    globals
        .wait
        .then(|| wait_wire::parse_wait_timeout(&globals.wait_timeout))
        .transpose()
}

async fn dispatch_resource(
    resource: generated::GeneratedResource,
    globals: &GlobalArgs,
) -> Result<(), CliError> {
    let session = Session::new(globals)?;
    let wait = match wait_timeout(globals)? {
        None => None,
        Some(timeout) => {
            let plan = wait_wire::peek_wait_plan(&resource)?.ok_or_else(|| {
                CliError::User("--wait is not supported on this command".to_string())
            })?;
            Some((plan, timeout))
        }
    };

    let client = session.client().await?;
    let mut result = generated::dispatch_generated(resource, &client, &session.ctx()).await?;

    if let Some((plan, timeout)) = wait {
        if globals.dry_run {
            wait_wire::print_dry_run_wait(&wait_wire::describe_wait_plan(&plan), timeout);
        } else {
            let response = match result {
                CliOutput::Single(value) => value,
                _ => Value::Null,
            };
            result = wait_wire::run_wait_plan(plan, response, &client, timeout).await?;
        }
    }
    render(&result, globals)
}

/// Pass a generated resource command to [`dispatch_resource`].
macro_rules! dispatch_uniform {
    ($globals:ident, $command:ident, $variant:ident) => {
        dispatch_resource(
            generated::GeneratedResource::$variant { command: $command },
            &$globals,
        )
        .await
    };
}

pub(crate) async fn run(cli: Cli) -> Result<(), CliError> {
    let Cli { globals, command } = cli;
    match command {
        Commands::Login => {
            let session = Session::new(&globals)?;
            porcelain::login::login(&session.params()?, &session.token_file()?).await
        }
        Commands::Logout => {
            if let Ok(session) = Session::new(&globals) {
                let params = session.params().ok();
                return porcelain::login::logout(&session.context_name, params.as_ref()).await;
            }
            // Deleting the file must also work without a usable context.
            let config = load_config(&globals)?;
            let name = resolve_context_name(config.as_ref(), globals.context.as_deref())?;
            porcelain::login::logout(&name, None).await
        }
        Commands::Status => {
            let session = Session::new(&globals)?;
            let client = session.connect().await?;
            render(&porcelain::status::status(&client).await?, &globals)
        }
        Commands::Config(cmd) => handle_config(cmd, &globals),
        Commands::Ops(cmd) => run_ops(cmd, &globals).await,
        Commands::Completions { shell } => {
            use clap::CommandFactory;
            clap_complete::generate(
                shell,
                &mut Cli::command(),
                "nifictl",
                &mut std::io::stdout(),
            );
            Ok(())
        }
        Commands::Flow { command } => match command {
            FlowCommand::Generated(command) => dispatch_uniform!(globals, command, Flow),
            command => run_flow(command, &globals).await,
        },
        Commands::Access { command } => dispatch_uniform!(globals, command, Access),
        Commands::Authentication { command } => dispatch_uniform!(globals, command, Authentication),
        Commands::Connections { command } => dispatch_uniform!(globals, command, Connections),
        Commands::Connectors { command } => dispatch_uniform!(globals, command, Connectors),
        Commands::Controller { command } => dispatch_uniform!(globals, command, Controller),
        Commands::ControllerServices { command } => {
            dispatch_uniform!(globals, command, ControllerServices)
        }
        Commands::Counters { command } => dispatch_uniform!(globals, command, Counters),
        Commands::DataTransfer { command } => dispatch_uniform!(globals, command, DataTransfer),
        Commands::FlowFileQueues { command } => dispatch_uniform!(globals, command, FlowFileQueues),
        Commands::Funnels { command } => dispatch_uniform!(globals, command, Funnels),
        Commands::InputPorts { command } => dispatch_uniform!(globals, command, InputPorts),
        Commands::Labels { command } => dispatch_uniform!(globals, command, Labels),
        Commands::OutputPorts { command } => dispatch_uniform!(globals, command, OutputPorts),
        Commands::ParameterContexts { command } => {
            dispatch_uniform!(globals, command, ParameterContexts)
        }
        Commands::ParameterProviders { command } => {
            dispatch_uniform!(globals, command, ParameterProviders)
        }
        Commands::Policies { command } => dispatch_uniform!(globals, command, Policies),
        Commands::ProcessGroups { command } => dispatch_uniform!(globals, command, ProcessGroups),
        Commands::Processors { command } => dispatch_uniform!(globals, command, Processors),
        Commands::Provenance { command } => dispatch_uniform!(globals, command, Provenance),
        Commands::ProvenanceEvents { command } => {
            dispatch_uniform!(globals, command, ProvenanceEvents)
        }
        Commands::RemoteProcessGroups { command } => {
            dispatch_uniform!(globals, command, RemoteProcessGroups)
        }
        Commands::ReportingTasks { command } => dispatch_uniform!(globals, command, ReportingTasks),
        Commands::Resources { command } => dispatch_uniform!(globals, command, Resources),
        Commands::SiteToSite { command } => dispatch_uniform!(globals, command, SiteToSite),
        Commands::Snippets { command } => dispatch_uniform!(globals, command, Snippets),
        Commands::SystemDiagnostics { command } => {
            dispatch_uniform!(globals, command, SystemDiagnostics)
        }
        Commands::Tenants { command } => dispatch_uniform!(globals, command, Tenants),
        Commands::Versions { command } => dispatch_uniform!(globals, command, Versions),
    }
}

async fn run_ops(cmd: OpsCommand, globals: &GlobalArgs) -> Result<(), CliError> {
    let session = Session::new(globals)?;
    let wait = wait_timeout(globals)?;
    confirm::run_for_ops(&cmd, &session.ctx())?;

    let client = session.client().await?;
    let result = porcelain::ops::run(&client, &cmd, &session.ctx()).await?;
    if let Some(timeout) = wait {
        if globals.dry_run {
            wait_wire::print_dry_run_wait(&porcelain::ops::describe_wait(&cmd), timeout);
        } else {
            let config = WaitConfig {
                timeout,
                ..Default::default()
            };
            porcelain::ops::wait_for_ops(&client, &cmd, config).await?;
        }
    }
    render(&result, globals)
}

/// Run `flow export`, `import` or `replace`.
async fn run_flow(command: FlowCommand, globals: &GlobalArgs) -> Result<(), CliError> {
    if globals.wait {
        return Err(CliError::User(
            "--wait is not supported on flow export, import and replace".to_string(),
        ));
    }
    let session = Session::new(globals)?;
    let wait = WaitConfig {
        timeout: wait_wire::parse_wait_timeout(&globals.wait_timeout)?,
        ..Default::default()
    };
    let ctx = session.ctx();
    confirm::run_for_flow(&command, &ctx)?;

    let client = session.client().await?;
    let result = match command {
        FlowCommand::Export(args) => {
            porcelain::flow::export(
                &client,
                &args.pg_id,
                args.output.as_deref(),
                args.include_referenced_services,
                args.include_component_state,
                &ctx,
            )
            .await?
        }
        FlowCommand::Import(args) => {
            porcelain::flow::import(
                &client,
                &args.parent_pg_id,
                &args.file,
                args.name.as_deref(),
                &ctx,
            )
            .await?
        }
        FlowCommand::Replace(args) => {
            porcelain::flow::replace(
                &client,
                &args.pg_id,
                &args.file,
                args.stop_first,
                wait,
                &ctx,
            )
            .await?
        }
        FlowCommand::Generated(_) => unreachable!("handled in run()"),
    };
    render(&result, globals)
}

fn handle_config(cmd: ConfigCommand, globals: &GlobalArgs) -> Result<(), CliError> {
    let path = config_path(globals)?;
    match cmd {
        ConfigCommand::View => {
            let Some(cfg) = read_config(&path)? else {
                println!("No config file found");
                return Ok(());
            };
            println!("Config file: {}", path.display());
            println!(
                "Current context: {}",
                cfg.current_context.as_deref().unwrap_or("(none)")
            );
            println!("Contexts ({}):", cfg.contexts.len());
            for ctx in &cfg.contexts {
                println!(
                    "  {} {} ({})",
                    active_marker(&cfg, ctx),
                    ctx.name,
                    visible_url(&ctx.url)
                );
            }
            Ok(())
        }
        ConfigCommand::Contexts => {
            let Some(cfg) = read_config(&path)? else {
                println!("No config file found");
                return Ok(());
            };
            for ctx in &cfg.contexts {
                println!("{} {}", active_marker(&cfg, ctx), ctx.name);
            }
            Ok(())
        }
        ConfigCommand::UseContext { name } => {
            require_file(&path)?;
            porcelain::config_cmd::use_context(&path, &name)
        }
        ConfigCommand::DeleteContext { name } => {
            require_file(&path)?;
            porcelain::config_cmd::delete_context(&path, &name)
        }
    }
}

/// Hide a URL that contains credentials.
fn visible_url(url: &str) -> &str {
    if has_user_info(url) {
        "<URL with credentials>"
    } else {
        url
    }
}

fn active_marker(cfg: &Config, ctx: &Context) -> &'static str {
    if cfg.current_context.as_deref() == Some(&ctx.name) {
        "*"
    } else {
        " "
    }
}

fn config_path(globals: &GlobalArgs) -> Result<PathBuf, CliError> {
    globals
        .config
        .clone()
        .or_else(Config::default_path)
        .ok_or_else(|| {
            CliError::User("cannot find your home directory; set HOME or pass --config".to_string())
        })
}

fn require_file(path: &Path) -> Result<(), CliError> {
    if path.exists() {
        Ok(())
    } else {
        Err(CliError::User(format!(
            "config file not found: {}",
            path.display()
        )))
    }
}

/// Read the config file. `None` if it does not exist.
fn read_config(path: &Path) -> Result<Option<Config>, CliError> {
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(Config::load(path)?))
}

/// Read the config file. The default file is optional, but one named with
/// `--config` or `NIFICTL_CONFIG` must exist.
fn load_config(globals: &GlobalArgs) -> Result<Option<Config>, CliError> {
    if let Some(path) = &globals.config {
        require_file(path)?;
    }
    match config_path(globals) {
        Ok(path) => read_config(&path),
        Err(_) => Ok(None),
    }
}

/// The context name used for the token cache: `--context`, then the
/// config's `current_context`, then `default`.
fn resolve_context_name(cfg: Option<&Config>, name: Option<&str>) -> Result<String, CliError> {
    let resolved = name
        .or_else(|| cfg.and_then(|c| c.current_context.as_deref()))
        .unwrap_or("default");
    validate_context_name(resolved)?;
    Ok(resolved.to_string())
}

/// Reject context names that cannot be used as a file name in
/// `~/.nifictl/tokens/`: empty names, `.`, `..`, and names with a path
/// separator or NUL byte.
pub(crate) fn validate_context_name(name: &str) -> Result<(), CliError> {
    if name.is_empty() {
        return Err(CliError::User("context name must not be empty".to_string()));
    }
    if name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name == ".."
        || name == "."
    {
        return Err(CliError::User(format!(
            "invalid context name '{name}': must not contain '/', '\\\\', '..', or NUL"
        )));
    }
    Ok(())
}

/// Find the context named by `--context`, or else the active one.
fn resolve_context(cfg: Option<Config>, globals: &GlobalArgs) -> Result<Option<Context>, CliError> {
    let path = globals.config.clone().or_else(Config::default_path);
    let path = path.unwrap_or_default();
    let Some(name) = globals.context.as_deref() else {
        return Ok(cfg.and_then(|c| {
            let name = c.current_context?;
            c.contexts.into_iter().find(|ctx| ctx.name == name)
        }));
    };
    cfg.and_then(|c| c.contexts.into_iter().find(|ctx| ctx.name == name))
        .map(Some)
        .ok_or_else(|| {
            CliError::User(format!(
                "context '{name}' not found in config file {}",
                path.display()
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_context_name_rejects_path_traversal() {
        for bad in [
            "../etc/passwd",
            "..",
            ".",
            "foo/bar",
            "foo\\bar",
            "with\0nul",
            "",
            "a/../b",
        ] {
            let err = validate_context_name(bad)
                .err()
                .unwrap_or_else(|| panic!("expected rejection for {bad:?}"));
            assert!(matches!(err, CliError::User(_)));
        }
    }

    #[test]
    fn validate_context_name_accepts_normal_names() {
        for good in ["default", "prod", "staging-1", "dev_test", "a.b", "team:1"] {
            assert!(
                validate_context_name(good).is_ok(),
                "expected {good:?} to be accepted"
            );
        }
    }
}
