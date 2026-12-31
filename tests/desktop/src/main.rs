// SPDX-License-Identifier: GPL-3.0-or-later
//! One helper per disposable Windows desktop. A closed pipe releases the job.
mod automation;
mod session;
mod windows;

use serde_json::{Value, json};
use session::Session;
use std::io::{self, BufRead, Result, Write};

fn invalid() -> io::Error {
    io::Error::other("Invalid desktop test request")
}

fn request(
    session: &mut Option<Session>,
    data: &Value,
    ui: &automation::Automation,
) -> Result<Value> {
    let text = |i: usize| data[i].as_str().ok_or_else(invalid);
    let number = |i: usize| {
        data[i]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(invalid)
    };
    let handle = || data[1].as_u64().map(|h| h as usize).ok_or_else(invalid);
    let operation = text(0)?;
    if operation == "start" && session.is_none() {
        let app = Session::launch(text(1)?, text(2)?, text(3)?)?;
        let pid = app.pid;
        *session = Some(app);
        return Ok(json!(pid));
    }
    let app = session.as_mut().ok_or_else(invalid)?;
    match operation {
        "wait" => return Ok(json!(app.exited(number(1)?.clamp(0, 70000) as u32)?)),
        "command" => app.wait_command()?,
        "alive" => {
            if app.exited(0)? {
                return Err(io::Error::other(format!(
                    "Vez exited during {} (PID {})",
                    text(1)?,
                    app.pid
                )));
            }
        }
        "editor" | "launched" => return Ok(json!(app.find(text(1)?, operation == "launched"))),
        "elements" => {
            let target = handle()?;
            if target == 0
                || (app.selected()? as usize != target && app.popup()? as usize != target)
            {
                return Err(invalid());
            }
            return ui.elements(target).map_err(io::Error::other);
        }
        "bounds" => return app.bounds(),
        "windows" => return Ok(json!(app.editor_windows())),
        "titles" => return Ok(json!(app.titles())),
        "select" => app.select(handle()?)?,
        "popup" => return Ok(json!(app.popup()? as usize)),
        "close" => app.close(handle()?)?,
        "button" => app.button(handle()?)?,
        "choose" => return Ok(json!(app.choose(text(1)?)?)),
        "size" | "client" => return Ok(json!(app.size(operation == "client")?)),
        "bottom" => return Ok(json!(app.bottom()?)),
        "resize" => app.resize(number(1)?, number(2)?)?,
        "key" => app.key(number(1)? as u32)?,
        "scroll" => app.mouse(number(1)?, number(2)?, Some(number(3)?))?,
        "click" => app.mouse(number(1)?, number(2)?, None)?,
        _ => return Err(invalid()),
    }
    Ok(Value::Null)
}

fn main() -> Result<()> {
    let apartment = automation::Apartment::open().map_err(io::Error::other)?;
    let ui = automation::Automation::new(&apartment).map_err(io::Error::other)?;
    let mut session = None;
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let data = serde_json::from_str(&line?)?;
        let response = match request(&mut session, &data, &ui) {
            Ok(value) => json!({"value":value}),
            Err(error) => json!({"error":error.to_string()}),
        };
        writeln!(out, "{response}")?;
        out.flush()?;
    }
    Ok(())
}
