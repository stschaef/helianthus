//! `helia sync`, `helia history` and `helia deploy`: the multi-device sync
//! of a project (crates/helia-sync, docs/manual/sync.md).

use std::process::ExitCode;
use std::time::Duration;

use camino::Utf8PathBuf;
use clap::Subcommand;
use helia_sync::config::{ClientConfig, Devices, ServerConfig, config_dir, expand};
use serde_json::{Value, json};

#[derive(Subcommand)]
pub enum SyncCmd {
    /// Run the hub server (on the machine that holds the history).
    Serve {
        /// Default: ~/.config/helia/sync-server.toml.
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// Keep this device's tree in sync with the server.
    Run {
        /// Default: ~/.config/helia/sync.toml.
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// Show the server's view: files in sync, time since the last edit.
    Status {
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// Manage the devices allowed to sync (on the server).
    Device {
        #[command(subcommand)]
        cmd: DeviceCmd,
    },
}

#[derive(Subcommand)]
pub enum DeviceCmd {
    /// Allow a device; prints its token once, for its token file.
    Add {
        name: String,
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// Revoke a device's token.
    Remove {
        name: String,
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    List {
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum HistoryCmd {
    /// Recent history, of the tree or one file.
    Log {
        path: Option<String>,
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// What a revision changed, or what changed since the last commit.
    Diff {
        #[arg(long)]
        rev: Option<String>,
        path: Option<String>,
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// Commit now instead of at the next quiet point.
    Commit {
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// Name the current point (a git tag).
    Label {
        name: String,
        #[arg(short, long)]
        message: Option<String>,
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// Bring back a file (or the whole tree) as it was at REV; it syncs as an edit.
    Restore {
        rev: String,
        path: Option<String>,
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
}

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::FAILURE
}

fn server_config(p: &Option<Utf8PathBuf>) -> Result<ServerConfig, ExitCode> {
    let path = p.clone().unwrap_or_else(|| config_dir().join("sync-server.toml"));
    ServerConfig::load(&path).map_err(fail)
}

fn client_config(p: &Option<Utf8PathBuf>) -> Result<ClientConfig, ExitCode> {
    let path = p.clone().unwrap_or_else(|| config_dir().join("sync.toml"));
    ClientConfig::load(&path).map_err(fail)
}

fn call(p: &Option<Utf8PathBuf>, method: &str, params: Value, wait: Duration) -> Result<Value, ExitCode> {
    let c = client_config(p)?;
    helia_sync::client::call(&c, method, params, wait).map_err(fail)
}

fn today() -> String {
    std::process::Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub fn sync(cmd: &SyncCmd) -> ExitCode {
    let r = (|| -> Result<ExitCode, ExitCode> {
        match cmd {
            SyncCmd::Serve { config } => {
                let c = server_config(config)?;
                helia_sync::server::serve(c).map_err(fail)?;
            }
            SyncCmd::Run { config } => {
                let c = client_config(config)?;
                helia_sync::client::run(&c).map_err(fail)?;
            }
            SyncCmd::Status { config } => {
                let v = call(config, "status", json!({}), Duration::from_secs(30))?;
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            }
            SyncCmd::Device { cmd } => {
                let (config, name) = match cmd {
                    DeviceCmd::Add { config, name } | DeviceCmd::Remove { config, name } => (config, Some(name)),
                    DeviceCmd::List { config } => (config, None),
                };
                let c = server_config(config)?;
                let path = expand(&c.devices);
                let mut d = Devices::load(&path);
                match (cmd, name) {
                    (DeviceCmd::Add { .. }, Some(n)) => {
                        let token = d.add(n, &today());
                        d.save(&path).map_err(fail)?;
                        eprintln!("added {n}; put this token in the device's ~/.config/helia/sync-token (shown once):");
                        println!("{token}");
                    }
                    (DeviceCmd::Remove { .. }, Some(n)) => {
                        if d.devices.remove(n).is_none() {
                            return Err(fail(format!("no device {n}")));
                        }
                        d.save(&path).map_err(fail)?;
                        eprintln!("removed {n}; its token no longer works");
                    }
                    _ => {
                        for (n, dev) in &d.devices {
                            println!("{n}\t{}", dev.added);
                        }
                    }
                }
            }
        }
        Ok(ExitCode::SUCCESS)
    })();
    r.unwrap_or_else(|c| c)
}

pub fn history(cmd: &HistoryCmd) -> ExitCode {
    let wait = Duration::from_secs(60);
    let r = (|| -> Result<(), ExitCode> {
        match cmd {
            HistoryCmd::Log { path, limit, config } => {
                let v = call(config, "history.log", json!({"path": path, "limit": limit}), wait)?;
                for row in v.as_array().into_iter().flatten() {
                    let s = |k: &str| row[k].as_str().unwrap_or("").to_string();
                    println!("{}  {}  {}", s("rev"), s("date"), s("subject"));
                }
            }
            HistoryCmd::Diff { rev, path, config } => {
                let v = call(config, "history.diff", json!({"rev": rev, "path": path}), wait)?;
                print!("{}", v.as_str().unwrap_or(""));
            }
            HistoryCmd::Commit { config } => {
                call(config, "history.commit", json!({}), wait)?;
            }
            HistoryCmd::Label { name, message, config } => {
                let v = call(config, "history.label", json!({"name": name, "message": message}), wait)?;
                println!("labelled {} as {name}", v.as_str().unwrap_or(""));
            }
            HistoryCmd::Restore { rev, path, config } => {
                let v = call(config, "history.restore", json!({"rev": rev, "path": path}), wait)?;
                println!("{}", v.as_str().unwrap_or(""));
            }
        }
        Ok(())
    })();
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(c) => c,
    }
}

pub fn deploy(target: &str, dry_run: bool, config: &Option<Utf8PathBuf>) -> ExitCode {
    let params = json!({"target": target, "dry-run": dry_run});
    match call(config, "deploy", params, Duration::from_secs(1800)) {
        Ok(v) => {
            print!("{}", v["output"].as_str().unwrap_or(""));
            if v["ok"].as_bool() == Some(true) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Err(c) => c,
    }
}
