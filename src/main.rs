mod app;
mod doc;
mod git;
mod scan;
mod term;
#[cfg(test)]
mod tests;
mod ui;

use std::{
    env,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use clap::Parser;
use crossterm::{
    event, queue,
    terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use ratatui::{Terminal, backend::CrosstermBackend};

/// How often to look for changes made by other programs.
const TICK: Duration = Duration::from_secs(1);

/// A small terminal editor for the .todo.md files in your repos.
#[derive(Parser)]
#[command(version = ui::VERSION)]
struct Args {
    /// The folder your repos are in
    #[arg(env = "TODOZ_ROOT", default_value = "~/Git")]
    root: PathBuf,
}

fn main() -> Result<()> {
    let root = expand_home(Args::parse().root);
    let root = root
        .canonicalize()
        .with_context(|| format!("can't open {} (set TODOZ_ROOT)", root.display()))?;
    ensure!(io::stdout().is_terminal(), "todoz needs a terminal");
    let home = env::home_dir().and_then(|home| home.canonicalize().ok());
    let cwd = env::current_dir().ok();
    let mut app = app::App::new(root.clone(), home.as_deref(), cwd.as_deref())
        .with_context(|| format!("can't read {}", root.display()))?;

    let _session = term::Session::start()?;
    run(&mut app)?;
    Ok(())
}

fn run(app: &mut app::App) -> io::Result<()> {
    let mut out = io::stdout();
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut ticked = Instant::now();
    while !app.quit {
        out.write_all(std::mem::take(&mut app.escapes).as_bytes())?;
        queue!(out, BeginSynchronizedUpdate)?;
        terminal.draw(|frame| ui::draw(frame, app))?;
        queue!(out, EndSynchronizedUpdate)?;
        out.flush()?;

        // Handle everything that has arrived before drawing again.
        let mut wait = TICK.saturating_sub(ticked.elapsed());
        while !app.quit && event::poll(wait)? {
            app.handle(event::read()?);
            wait = Duration::ZERO;
        }
        if ticked.elapsed() >= TICK {
            app.tick();
            ticked = Instant::now();
        }
    }
    Ok(())
}

/// The shell expands ~, but environment variables set elsewhere may keep it.
fn expand_home(path: PathBuf) -> PathBuf {
    match (path.strip_prefix("~"), env::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path,
    }
}
