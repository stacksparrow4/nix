mod app;
mod conversation;
mod editor;
mod keymap;
mod text;
mod tree;
mod ui;
mod vi;

use std::{io::Write, sync::Arc, time::Duration};

use base64::prelude::*;
use futures::StreamExt;
use rai_client::{Connection, Incoming, Runner};
use rai_protocol::Hello;
use ratatui::crossterm::{
    cursor::SetCursorStyle,
    event::{Event as TermEvent, EventStream, KeyEventKind},
    execute,
};
use tokio::sync::mpsc;

use crate::{
    app::{App, Local},
    keymap::Mode,
};

const TICK: Duration = Duration::from_millis(250);

pub async fn run(
    conn: Arc<Connection>,
    hello: Hello,
    mut in_rx: mpsc::UnboundedReceiver<Incoming>,
    runner: Runner,
    label: String,
) -> Result<(), String> {
    let (local_tx, mut local_rx) = mpsc::unbounded_channel::<Local>();

    let mut terminal = ratatui::init();
    let mut app = App::new(conn, runner, local_tx, label);
    app.on_hello(hello);
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(TICK);
    let mut exit_error: Option<String> = None;
    let mut bar: Option<bool> = None;

    loop {
        if let Err(e) = terminal.draw(|f| ui::draw(f, &mut app)) {
            exit_error = Some(format!("Failed to draw: {e}"));
            break;
        }

        let want_bar = matches!(app.mode, Mode::Insert | Mode::Search);
        if bar != Some(want_bar) {
            let style = if want_bar {
                SetCursorStyle::SteadyBar
            } else {
                SetCursorStyle::SteadyBlock
            };
            let _ = execute!(std::io::stdout(), style);
            bar = Some(want_bar);
        }

        if let Some(text) = app.yank.take() {
            let mut stdout = std::io::stdout();
            let _ = write!(stdout, "\x1b]52;c;{}\x07", BASE64_STANDARD.encode(text));
            let _ = stdout.flush();
        }

        if app.quit {
            break;
        }

        tokio::select! {
            ev = events.next() => match ev {
                Some(Ok(TermEvent::Key(key))) if key.kind != KeyEventKind::Release => app.on_key(key),
                Some(Ok(_)) => {}
                Some(Err(e)) => {
                    exit_error = Some(format!("Terminal error: {e}"));
                    break;
                }
                None => break,
            },
            msg = in_rx.recv() => match msg {
                Some(msg) => {
                    exit_error = app.on_incoming(msg);
                    while exit_error.is_none()
                        && let Ok(next) = in_rx.try_recv()
                    {
                        exit_error = app.on_incoming(next);
                    }
                    if exit_error.is_some() {
                        break;
                    }
                }
                None => {
                    exit_error = Some("Server disconnected".to_string());
                    break;
                }
            },
            Some(msg) = local_rx.recv() => app.on_local(msg),
            _ = tick.tick() => {}
        }
    }

    let _ = execute!(std::io::stdout(), SetCursorStyle::DefaultUserShape);
    ratatui::restore();

    match exit_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
