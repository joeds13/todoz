mod app;
mod doc;
mod git;
mod picker;
mod scan;
mod term;
#[cfg(test)]
mod tests;
mod ui;
mod width;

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
    terminal::{BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate},
};
use ratatui::{Terminal, backend::CrosstermBackend};

/// How often to look for changes made by other programs.
const TICK: Duration = Duration::from_secs(1);

/// How long to spend measuring characters before drawing.
const MEASURE_LIMIT: Duration = Duration::from_millis(200);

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
    let mut asking = true;
    while !app.quit {
        let measured = asking && measure(app, &mut asking);
        out.write_all(std::mem::take(&mut app.escapes).as_bytes())?;
        queue!(out, BeginSynchronizedUpdate)?;
        if measured {
            // Draw it all again. Terminal::clear would need another answer from
            // the terminal, and there may not be one.
            queue!(out, Clear(ClearType::All))?;
            terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        }
        terminal.draw(|frame| ui::draw(frame, app))?;
        queue!(out, EndSynchronizedUpdate)?;
        out.flush()?;

        // Handle everything that has arrived before drawing again.
        let mut wait = if measured {
            Duration::ZERO // there may be more to measure
        } else {
            TICK.saturating_sub(ticked.elapsed())
        };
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

/// Asks the terminal about characters it hasn't drawn before. Returns whether
/// it did, as that writes over the screen. Stops asking if there's no answer.
fn measure(app: &mut app::App, asking: &mut bool) -> bool {
    let unknown = app.unknown_widths();
    let started = Instant::now();
    for grapheme in &unknown {
        match term::measure(grapheme) {
            Ok(Some(width)) => app.widths.learn(grapheme, width),
            // It wrapped, so the window is tiny. Any answer will do.
            Ok(None) => app.widths.learn(grapheme, 1),
            Err(_) => *asking = false,
        }
        // Over a slow connection, leave the rest until after drawing.
        if !*asking || started.elapsed() > MEASURE_LIMIT {
            break;
        }
    }
    !unknown.is_empty()
}

/// The shell expands ~, but environment variables set elsewhere may keep it.
fn expand_home(path: PathBuf) -> PathBuf {
    match (path.strip_prefix("~"), env::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path,
    }
}
