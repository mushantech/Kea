//! CLI routing. Keep terminal and provider setup independent from the agent.
mod live;
mod setup;
mod terminal;
mod tui;
mod web;
use clap::{Parser, Subcommand};
use kea::{
    Profile,
    agent::{self, Agent, Effort, Options, harness},
    config::Config,
    error::{Result, UNCONFIGURED},
};
use serde_json::json;
use setup::{Setup, setup};
use std::{
    io::{self, IsTerminal},
    path::PathBuf,
    process::ExitCode,
};
use terminal::{display, line, report, request, stdin_prompt};
#[derive(Parser)]
#[command(
    name = "kea",
    version,
    about = "Local Bash agent with editable context and a versioned Rust harness"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Session name. Defaults to default or a stable project-specific name.
    #[arg(short, long, global = true)]
    session: Option<String>,
    /// Give the agent read/write access to this project. The default is a private directory.
    #[arg(short, long, global = true)]
    workspace: Option<PathBuf>,
    /// Disable network access for tools. Model requests still use your configured endpoint.
    #[arg(long, global = true)]
    offline: bool,
    /// Omit explicit reasoning settings with auto.
    #[arg(long, global = true, value_enum, default_value = "auto")]
    effort: Effort,
    /// Emit one JSON object per line for programmatic use.
    #[arg(long, global = true)]
    json: bool,
}
#[derive(Subcommand)]
enum Command {
    /// Desktop-only model listing or isolated no-tool inference via stdin.
    #[command(hide = true)]
    Probe,
    /// Configure a model using a hidden key prompt, stdin or an environment variable.
    Init(Setup),
    /// Chat interactively. With redirected input, read one prompt to EOF.
    Chat,
    /// Open this local session in the default web browser.
    Web {
        /// Print the local URL without launching the browser.
        #[arg(long)]
        no_open: bool,
        /// Choose a loopback port. Defaults to a free port.
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Recover using the bundled UI without changing personal files.
        #[arg(long)]
        builtin: bool,
        /// Consume a private channel control pipe from the desktop host.
        #[arg(long, hide = true, requires_all = ["no_open", "json"])]
        desktop: bool,
    },
    /// Print the editable personal UI directory.
    Ui,
    /// Submit one request. Omit the text or use "-" to read stdin.
    Run { prompt: Option<String> },
    /// List models advertised by the configured provider, without generating a reply.
    Models,
    /// List local session names.
    Sessions,
    /// Inspect the original requests, public events and terminal outcomes of a session.
    History,
    /// Read the exact retained context used to seed the next request.
    Context,
    /// Verify local tools without contacting your model.
    Doctor,
    /// Inspect, test, evolve or revert the local Rust harness policy.
    Harness {
        #[command(subcommand)]
        action: Method,
    },
}
#[derive(Subcommand)]
enum Method {
    History,
    /// Write a copy of the active policy to a new directory.
    Export {
        directory: PathBuf,
    },
    /// Run the comparison without changing the active policy.
    Test {
        directory: PathBuf,
    },
    /// Replay a candidate and commit only a reproducible gain.
    Evolve {
        directory: PathBuf,
        #[arg(short, long)]
        message: String,
    },
    /// Append a revision restoring an earlier full commit ID or initial.
    Restore {
        revision: String,
    },
}
fn desktop_channel() -> Result<Option<String>> {
    use std::io::{BufRead, Read};
    loop {
        let mut line = zeroize::Zeroizing::new(String::new());
        if io::stdin()
            .lock()
            .take(8 * 1024 * 1024)
            .read_line(&mut line)?
            == 0
        {
            return Ok(None);
        }
        if !line.ends_with('\n') {
            return Err(kea::error::CONFIG);
        }
        if !kea::config::desktop::surface::consume(&line) {
            return kea::config::desktop::update(&line).map(Some);
        }
    }
}
async fn desktop_updates(server: &web::Server) {
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    // A thread blocked on the parent pipe must not hold the runtime open.
    std::thread::spawn(move || {
        loop {
            let result = desktop_channel();
            if matches!(result, Ok(None)) || tx.blocking_send(result).is_err() {
                break;
            }
        }
    });
    while let Some(result) = rx.recv().await {
        if let Ok(Some(model)) = result {
            server.refresh_channel(&model);
            println!("{}", json!({"kind":"updated"}));
        } else {
            println!("{}", json!({"kind":"rejected"}));
        }
    }
}
async fn execute(cli: Cli) -> Result<bool> {
    if matches!(cli.command, Some(Command::Probe)) {
        let input = zeroize::Zeroizing::new(stdin_prompt()?);
        let reply = kea::agent::probe(&input).await?;
        display(&reply, true);
        return Ok(true);
    }
    let profile = Profile::open()?;
    let compact = cli.json;
    let cmd = cli.command.unwrap_or(Command::Chat);
    let data = match cmd {
        Command::Probe => unreachable!(),
        Command::Init(options) => setup(&profile, options).await?,
        Command::Doctor => agent::doctor(&profile).await?,
        Command::Models => json!({"models": Config::load(&profile)?.models().await?}),
        Command::Sessions => json!({"sessions":profile.sessions()?}),
        Command::Context => agent::working_context(
            &profile,
            &agent::session_name(cli.session.as_deref(), cli.workspace.as_deref())?,
        )?,
        Command::History => agent::history(
            &profile,
            &agent::session_name(cli.session.as_deref(), cli.workspace.as_deref())?,
        )?,
        Command::Harness { action } => {
            let mut ok = true;
            let value = match action {
                Method::History => harness::history(&profile)?,
                Method::Export { directory } => harness::export(&profile, &directory)?,
                Method::Restore { revision } => harness::restore(&profile, &revision)?,
                Method::Test { directory } => {
                    let v = harness::evaluate(&profile, &directory, None)?;
                    ok = v["evidence"]["eligible"] == true;
                    v
                }
                Method::Evolve { directory, message } => {
                    let v = harness::evaluate(&profile, &directory, Some(message))?;
                    ok = v["activated"] == true;
                    v
                }
            };
            display(&value, compact);
            return Ok(ok);
        }
        Command::Ui => json!({"directory":agent::ui::open(&profile)?}),
        Command::Run { .. } | Command::Chat | Command::Web { .. } => {
            let interactive = matches!(cmd, Command::Chat) && io::stdin().is_terminal();
            if (interactive || (matches!(cmd, Command::Web { .. }) && io::stdin().is_terminal()))
                && matches!(Config::load(&profile), Err(e) if e == UNCONFIGURED)
            {
                setup(&profile, Setup::default()).await?;
            }
            let options = Options {
                session: cli.session,
                workspace: cli.workspace,
                offline: cli.offline,
                effort: cli.effort,
                ..Default::default()
            };
            if let Command::Web {
                no_open,
                port,
                builtin,
                desktop,
            } = cmd
            {
                if desktop {
                    desktop_channel()?.ok_or(kea::error::CONFIG)?;
                    if std::env::var_os("KEA_DESKTOP_SURFACE").as_deref()
                        == Some(std::ffi::OsStr::new("1"))
                    {
                        kea::config::desktop::surface::enable();
                    }
                }
                let live = live::Live::new(profile, options)?;
                let server = web::Server::start(live.clone(), port, builtin).await?;
                if compact {
                    println!("{}", json!({"kind":"listening","url":server.url}));
                } else {
                    println!("Kea   {}   Ctrl+C to stop", server.url);
                }
                if !no_open && !server.open() {
                    eprintln!("Open the local link above in your browser.");
                }
                if desktop {
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => (),
                        _ = desktop_updates(&server) => (),
                    }
                } else {
                    let _ = tokio::signal::ctrl_c().await;
                }
                server.shutdown().await;
                return Ok(true);
            }
            if interactive && !compact && tui::supported() {
                let live = live::Live::new(profile, options)?;
                let chat = live.clone();
                let result = tokio::task::spawn_blocking(move || tui::run(chat)).await;
                live.shutdown().await;
                result.map_err(|_| kea::error::STORAGE)??;
                return Ok(true);
            }
            let agent = Agent::new(profile, options);
            if interactive {
                eprintln!("Kea · /exit to quit");
                while let Some(goal) = line("›")? {
                    match goal.as_str() {
                        "/quit" | "/exit" => break,
                        "" => continue,
                        _ => {
                            if let Err(e) = request(&agent, &goal, compact).await {
                                report(e, compact)
                            }
                        }
                    }
                }
            } else {
                let text = match cmd {
                    Command::Run { prompt: Some(s) } if s != "-" => s,
                    _ => stdin_prompt()?,
                };
                request(&agent, &text, compact).await?;
            }
            return Ok(true);
        }
    };
    display(&data, compact);
    Ok(true)
}
pub(super) async fn run() -> ExitCode {
    let cli = Cli::parse();
    let as_json = cli.json;
    match execute(cli).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            report(e, as_json);
            ExitCode::FAILURE
        }
    }
}
