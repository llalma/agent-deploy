mod config_parser;
use std::fs;

use config_parser::AppConfig;

mod cli;
use cli::{Cli, Commands};

mod build;
use build::BuildSystem;

mod deployment;
mod init;

mod shared;

use clap::Parser;
use env_logger::Builder;

mod preflight;
use preflight::Preflight;

mod validate;
use validate::validate;

use crate::deployment::{AgentProjectConfig, DeploymentSystem, Platform, backend_hcl};

#[derive(Clone, Copy)]
enum Action {
    Deploy,
    Destroy,
}

impl Action {
    fn is_destroy(self) -> bool {
        matches!(self, Action::Destroy)
    }
    fn question(self) -> &'static str {
        match self {
            Action::Deploy => "Deploy these changes?",
            Action::Destroy => "Destroy the resources above?",
        }
    }
    fn done(self) -> &'static str {
        match self {
            Action::Deploy => "Deployment completed successfully!",
            Action::Destroy => "Successfully destroyed resources!",
        }
    }
    fn nothing_to_do(self) -> &'static str {
        match self {
            Action::Deploy => "No changes required. Nothing to deploy.",
            Action::Destroy => "Nothing to destroy.",
        }
    }
}

fn run_apply(
    action: Action,
    working_dir: &std::path::Path,
    tag: &str,
    deployment_system: &DeploymentSystem,
    app_config: &AppConfig,
    auto_approve: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let changes_required = prepare_terraform_plan(
        working_dir,
        tag,
        deployment_system,
        app_config,
        action.is_destroy(),
    )?;

    if !changes_required {
        log::info!("{}", action.nothing_to_do());
        return Ok(());
    }

    deployment_system.apply(working_dir, action.question(), auto_approve)?;
    log::info!("{}", action.done());
    Ok(())
}

fn prepare_terraform_plan(
    working_dir: &std::path::Path,
    tag: &str,
    deployment_system: &DeploymentSystem,
    app_config: &AppConfig,
    destroy: bool,
) -> Result<bool, Box<dyn std::error::Error>> {
    let mut agent_config =
        AgentProjectConfig::new(working_dir.join("agent.yaml"), &app_config.tags)?;
    if let Some(template) = app_config.build_config.image_repository.creation_template() {
        agent_config
            .platform_config
            .set_repository_prefix(template.to_string());
    }
    let hcl_bodies = agent_config.generate_hcl(tag);

    // State is not reliant on platform of agent
    let state_key = format!("{}/terraform.tfstate", agent_config.agent_config.name);
    let backend_path = working_dir.join("backend.tf");
    match backend_hcl(&app_config.deployment_config.state_location, &state_key) {
        Some(body) => fs::write(&backend_path, hcl::to_string(&body)?)?,

        // If switching to local from an existing state. Remove the file
        None => match fs::remove_file(&backend_path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        },
    }

    // Save to file
    let files = [
        (&hcl_bodies.generated, "generated.tf"),
        (&hcl_bodies.terraform, "terraform.tf"),
    ];

    for (body, filename) in files {
        let hcl_string = hcl::to_string(body)?;
        let file_path = working_dir.join(filename);
        fs::write(&file_path, hcl_string)?;
        log::info!("Successfully generated: {}", file_path.display());
    }

    // Init terraform folder
    deployment_system.init(working_dir)?;

    // Plan the terraform changes
    let changes_required = deployment_system.plan(working_dir, destroy)?;

    Ok(changes_required)
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    // Init only writes template files, so it doesn't need an app config
    if let Commands::Init {} = &cli.command {
        init::create_files(&cli.working_dir)?;
        return Ok(());
    }

    // Load the app config - This is config from a platform engineer perspective
    let app_config = AppConfig::load(&cli.config)?;

    Builder::new()
        .parse_filters(app_config.logging.level.as_ref())
        .init();

    // Run Validate before loading agent_config
    match &cli.command {
        Commands::Validate {} => {
            validate(cli.working_dir)?;
            return Ok(());
        }
        _ => {
            log::debug!("Only validate is handled before creating systems")
        }
    }

    // Load the agent project config (agent.yaml)
    let mut agent_config =
        AgentProjectConfig::new(cli.working_dir.join("agent.yaml"), &app_config.tags)?;
    if let Some(template) = app_config.build_config.image_repository.creation_template() {
        agent_config
            .platform_config
            .set_repository_prefix(template.to_string());
    }

    if agent_config.platform_config.is_experimental() {
        log::warn!(
            "Support for this platform is experimental: it is incomplete and may change or break."
        );
    }

    // Check everything this command needs is in place before running anything
    let mut preflight = Preflight::new();
    match &cli.command {
        Commands::Build { .. } => preflight.build(
            &app_config.build_config,
            &agent_config.platform_config,
            &cli.working_dir,
        ),
        Commands::Push { .. } => {
            preflight.push(&app_config.build_config, &agent_config.platform_config)
        }
        Commands::Plan { .. } | Commands::Apply { .. } | Commands::Destroy {} => {
            preflight.deployment(&app_config.deployment_config)
        }
        Commands::Deploy { .. } => {
            preflight.build(
                &app_config.build_config,
                &agent_config.platform_config,
                &cli.working_dir,
            );
            preflight.push(&app_config.build_config, &agent_config.platform_config);
            preflight.deployment(&app_config.deployment_config);
        }
        _ => {}
    }
    preflight.finish()?;

    // Parse the cli params
    match &cli.command {
        Commands::Build { tag } => {
            // Construct the build system
            let build_system = BuildSystem::new(
                &app_config.build_config,
                &agent_config.agent_config,
                &agent_config.platform_config,
                &cli.working_dir,
                tag,
            )?;

            // Build the image
            build_system.build()?;
        }
        Commands::Push { tag } => {
            // Pushes an image that `build` already created locally
            let build_system = BuildSystem::new(
                &app_config.build_config,
                &agent_config.agent_config,
                &agent_config.platform_config,
                &cli.working_dir,
                tag,
            )?;

            build_system.push(
                &agent_config.platform_config,
                &agent_config.agent_config,
                &agent_config.tags.clone().unwrap_or_default(),
            )?;
        }
        Commands::Plan { tag } => {
            let changes_required = prepare_terraform_plan(
                &cli.working_dir,
                tag,
                &DeploymentSystem::new(&app_config.deployment_config)?,
                &app_config,
                false,
            )?;

            if changes_required {
                log::info!("Plan complete: Terraform changes are required.");
            } else {
                log::info!("Plan complete: No changes required.");
            }
        }
        Commands::Apply { tag } => {
            run_apply(
                Action::Deploy,
                &cli.working_dir,
                tag,
                &DeploymentSystem::new(&app_config.deployment_config)?,
                &app_config,
                cli.yes,
            )?;
        }
        Commands::Destroy {} => {
            run_apply(
                Action::Destroy,
                &cli.working_dir,
                "latest",
                &DeploymentSystem::new(&app_config.deployment_config)?,
                &app_config,
                cli.yes,
            )?;
        }
        Commands::Deploy { tag } => {
            let build_system = BuildSystem::new(
                &app_config.build_config,
                &agent_config.agent_config,
                &agent_config.platform_config,
                &cli.working_dir,
                tag,
            )?;

            build_system.build()?;
            build_system.push(
                &agent_config.platform_config,
                &agent_config.agent_config,
                &agent_config.tags.clone().unwrap_or_default(),
            )?;
            run_apply(
                Action::Deploy,
                &cli.working_dir,
                tag,
                &DeploymentSystem::new(&app_config.deployment_config)?,
                &app_config,
                cli.yes,
            )?;
        }

        _ => {
            unreachable!()
        }
    }

    Ok(())
}
