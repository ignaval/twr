//! `twr request`: what the user asked the orchestrator for, tracked to its ending
//! (`request.list`, `request.drop`).

use std::path::Path;

use clap::Subcommand;
use serde_json::{json, Value};

use crate::{connect, str_of, table};

/// `twr request` subcommands.
#[derive(Debug, Subcommand, PartialEq)]
pub enum RequestCmd {
    /// List what you asked the orchestrator for: what is still open, then how the latest ones
    /// ended.
    #[command(alias = "ls")]
    List {
        /// Print the raw `request.list` JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show one request: its threads and, once it ended, what changed, what was checked and
    /// what is still open.
    Show {
        /// The request's id, as `twr request list` shows it (r3).
        id: String,
        /// Print the request's JSON.
        #[arg(long)]
        json: bool,
    },
    /// Give up on an open request. Its threads keep running.
    Drop {
        /// The request's id, as `twr request list` shows it (r3).
        id: String,
    },
}

/// Runs `cmd`.
pub async fn run(socket: &Path, cmd: RequestCmd) -> anyhow::Result<()> {
    let mut c = connect(socket).await?;
    match cmd {
        RequestCmd::List { json } => {
            let r = c.call("request.list", Value::Null).await?;
            if json {
                outln!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                out!("{}", list_text(&r));
            }
        }
        RequestCmd::Show { id, json } => {
            let r = c.call("request.list", Value::Null).await?;
            let request = r["requests"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["id"] == id.as_str())
                .ok_or_else(|| {
                    anyhow::anyhow!("no request {id} (`twr request list` shows them)")
                })?;
            if json {
                outln!("{}", serde_json::to_string_pretty(request)?);
            } else {
                out!("{}", show_text(request));
            }
        }
        RequestCmd::Drop { id } => {
            let r = c.call("request.drop", json!({ "id": id })).await?;
            outln!("Dropped: {}", str_of(&r["request"]["title"]));
        }
    }
    Ok(())
}

/// A request's state in words.
fn state(r: &Value) -> &str {
    match str_of(&r["state"]) {
        "open_points" => "open points",
        other => other,
    }
}

/// Its threads by name, each with its status while the request is open.
fn threads(r: &Value) -> String {
    let open = r["state"] == "open";
    let names: Vec<String> = r["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let name = str_of(&t["name"]);
            if open {
                format!("{name} ({})", str_of(&t["status"]))
            } else {
                name.to_string()
            }
        })
        .collect();
    if names.is_empty() {
        "-".into()
    } else {
        names.join(", ")
    }
}

fn list_text(r: &Value) -> String {
    let rows: Vec<[String; 4]> = r["requests"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            [
                str_of(&r["id"]).to_string(),
                state(r).to_string(),
                str_of(&r["title"]).to_string(),
                threads(r),
            ]
        })
        .collect();
    if rows.is_empty() {
        return "no requests yet: the orchestrator tracks what you ask it for\n".into();
    }
    table(&["ID", "STATE", "REQUEST", "THREADS"], &rows)
}

fn show_text(r: &Value) -> String {
    let mut out = format!(
        "{} {}: {}\nthreads: {}\n",
        str_of(&r["id"]),
        state(r),
        str_of(&r["title"]),
        threads(r)
    );
    let summary = str_of(&r["summary"]);
    if !summary.is_empty() {
        out.push_str(&format!("{summary}\n"));
    }
    let mut section = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            out.push_str(&format!("\n{title}\n"));
            for l in lines {
                out.push_str(&format!("  - {l}\n"));
            }
        }
    };
    let list = |key: &str| -> Vec<String> {
        r[key]
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| str_of(l).to_string())
            .collect()
    };
    section("Changed", list("changed"));
    section("Checked", list("checked"));
    section("Still open", list("open"));
    let work = r["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let line = format!("{}: {}", str_of(&f["name"]), str_of(&f["detail"]));
            match f["review"].as_str() {
                Some(review) => format!("{line}; {review}"),
                None => line,
            }
        })
        .collect();
    section("What twr found", work);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_shows() {
        let open = json!({"id": "r2", "state": "open", "title": "Fix the login",
            "threads": [{"thread": "t2", "name": "login", "status": "running"}],
            "summary": "", "changed": [], "checked": [], "open": [], "facts": []});
        let ended = json!({"id": "r1", "state": "open_points", "title": "Add rate limits",
            "threads": [{"thread": "t1", "name": "api", "status": "done"}],
            "summary": "Rate limits are in.",
            "changed": ["100 requests a minute per key"], "checked": ["the test suite passes"],
            "open": ["api: 1 commit, not on main yet"],
            "facts": [{"name": "api", "detail": "1 commit, not on main yet",
                       "review": "reviewed, no findings left"}]});
        let text = list_text(&json!({"requests": [open, ended]}));
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[1].starts_with("r2") && lines[1].ends_with("login (running)"));
        assert!(lines[2].contains("open points") && lines[2].ends_with("api"));
        assert_eq!(
            show_text(&ended),
            "r1 open points: Add rate limits\nthreads: api\nRate limits are in.\n\
             \nChanged\n  - 100 requests a minute per key\n\
             \nChecked\n  - the test suite passes\n\
             \nStill open\n  - api: 1 commit, not on main yet\n\
             \nWhat twr found\n  - api: 1 commit, not on main yet; reviewed, no findings left\n"
        );
        assert!(list_text(&json!({"requests": []})).starts_with("no requests yet"));
    }
}
