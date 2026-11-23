//! solartron: terminal control and monitor for the Solartron 1260
//! Impedance/Gain-Phase Analyzer over GPIB.

mod app;
mod impedance;
mod protocol;
mod recorder;
mod transport;
mod ui;
mod worker;

use app::{App, Device, Options, ShutdownGuard};
use clap::Parser;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event as TermEvent};
use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Duration;
use tracing_subscriber::EnvFilter;
use transport::{InputTerminator, Transport, TransportError, gpib::Gpib, sim1260::Sim1260};
use worker::WorkerConfig;

#[derive(Debug)]
enum AppError {
    Transport(TransportError),
    Terminal(io::Error),
    TraceLog {
        path: PathBuf,
        source: io::Error,
    },
    /// What went wrong while stopping the worker.
    Shutdown(Vec<String>),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Transport(e) => write!(
                f,
                "{e}\nhint: run with --sim to try the program without hardware"
            ),
            AppError::Terminal(e) => write!(f, "terminal: {e}"),
            AppError::TraceLog { path, source } => {
                write!(f, "trace log {}: {source}", path.display())
            }
            AppError::Shutdown(problems) => write!(f, "{}", problems.join("\n")),
        }
    }
}

impl std::error::Error for AppError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AppError::Transport(e) => Some(e),
            AppError::Terminal(e) | AppError::TraceLog { source: e, .. } => Some(e),
            AppError::Shutdown(_) => None,
        }
    }
}

impl From<TransportError> for AppError {
    fn from(e: TransportError) -> Self {
        AppError::Transport(e)
    }
}

impl From<io::Error> for AppError {
    fn from(e: io::Error) -> Self {
        AppError::Terminal(e)
    }
}

#[derive(Parser, Debug)]
#[command(
    version,
    about = "Terminal control & monitor for the Solartron 1260 (GPIB)"
)]
struct Args {
    /// Use the built-in 1260 simulator instead of real hardware.
    #[arg(long)]
    sim: bool,
    /// linux-gpib board index (minor number in /etc/gpib.conf).
    #[arg(long, default_value_t = 0)]
    board: u32,
    /// 1260 GPIB major address (even, rear-panel switches).
    #[arg(short = 'a', long, default_value_t = 12)]
    address: u32,
    /// Command terminator selected by the 1260's rear-panel F1/F2 switches.
    #[arg(long, value_enum, default_value_t = InputTerminator::Lf)]
    term: InputTerminator,
    /// Serial-poll interval in milliseconds.
    #[arg(long, default_value_t = 100)]
    poll_ms: u64,
    /// Timeout waiting for a query reply, in milliseconds.
    #[arg(long, default_value_t = 2000)]
    timeout_ms: u64,
    /// Directory for session logs and recordings.
    #[arg(long, default_value = "logs")]
    log_dir: PathBuf,
    /// Do not ask before :init or when quitting (quitting then sends BK).
    #[arg(long)]
    no_confirm: bool,
    /// Do not check each command with the error query (ER?).
    #[arg(long)]
    no_verify: bool,
    /// Run a command script at start-up.
    #[arg(long)]
    script: Option<String>,
}

fn open(args: &Args) -> Result<Box<dyn Transport>, TransportError> {
    if args.sim {
        return Ok(Box::new(Sim1260::new()));
    }
    Ok(Box::new(Gpib::open(args.board, args.address, args.term)?))
}

/// tracing goes to a file: stderr belongs to the TUI while it runs.
fn init_tracing(log_dir: &Path) -> Result<(), AppError> {
    let path = log_dir.join(format!(
        "solartron-{}.trace.log",
        recorder::local_time("%Y%m%d-%H%M%S")
    ));
    let trace_err = |source| AppError::TraceLog {
        path: path.clone(),
        source,
    };
    std::fs::create_dir_all(log_dir).map_err(trace_err)?;
    let file = File::create(&path).map_err(trace_err)?;
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_ansi(false)
        .with_writer(Mutex::new(file))
        .init();
    Ok(())
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App) -> io::Result<()> {
    while !app.quit {
        app.drain_events();
        app.tick();
        terminal.draw(|f| ui::draw(f, app))?;
        if event::poll(Duration::from_millis(50))?
            && let TermEvent::Key(k) = event::read()?
        {
            app.on_key(k);
        }
    }
    Ok(())
}

fn run(args: &Args) -> Result<(), AppError> {
    let handle = worker::spawn(
        open(args)?,
        WorkerConfig {
            poll_interval: Duration::from_millis(args.poll_ms.max(10)),
            reply_timeout: Duration::from_millis(args.timeout_ms.max(100)),
            ..Default::default()
        },
    );
    // the guard sends BK if the event loop panics
    let mut guard = ShutdownGuard(App::new(
        Device::new(handle),
        Options {
            no_confirm: args.no_confirm,
            verify: !args.no_verify,
            log_dir: args.log_dir.clone(),
        },
    ));
    let app = &mut guard.0;
    if let Some(s) = &args.script
        && let Err(e) = app.start_script(s)
    {
        app.log(app::LogKind::Error, e);
    }
    let mut terminal = ratatui::init();
    let looped = event_loop(&mut terminal, app);
    ratatui::restore();
    let break_first = looped.is_err() || app.quit_break;
    let stopped = app.shutdown(break_first);
    looped?;
    stopped.map_err(AppError::Shutdown)
}

fn main() -> ExitCode {
    let args = Args::parse();
    if let Err(e) = init_tracing(&args.log_dir) {
        eprintln!("solartron: {e}");
        return ExitCode::FAILURE;
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            eprintln!("solartron: {e}");
            ExitCode::FAILURE
        }
    }
}
