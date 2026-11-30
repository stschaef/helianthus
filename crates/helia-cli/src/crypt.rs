//! Encryption at rest (docs/manual/storage.md, "Encryption"):
//! `helia encrypt ID... | --marked | --stdin FILE`, `helia decrypt ID|FILE
//! [--stdout]`, `helia encryption status|rekey|check --staged|keygen`, `helia hook
//! install pre-commit`. Always in-process (a running daemon's watcher sees
//! the file changes).

use std::io::Read;
use std::process::ExitCode;

use camino::{Utf8Path, Utf8PathBuf};
use clap::{Args, Subcommand};
use helia_build::Project;
use helia_core::EntryId;

use crate::{Cli, open};

#[derive(Args)]
pub(crate) struct EncryptArgs {
    /// Entry IDs (`<id>.hel` becomes `<id>.hel.age`; the plaintext is removed
    /// after the round trip is verified). With `--stdin`: one entry ID or
    /// `.hel.age` path to write stdin to.
    ids: Vec<String>,
    /// Also every plaintext entry marked `encrypt: true`.
    #[arg(long)]
    marked: bool,
    /// Encrypt stdin into the named `.hel.age` file (editor saves).
    #[arg(long)]
    stdin: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub(crate) struct DecryptArgs {
    /// Entry ID or `.hel.age` path.
    target: String,
    /// Print the plaintext instead of replacing `<id>.hel.age` by `<id>.hel`.
    #[arg(long)]
    stdout: bool,
}

#[derive(Subcommand)]
pub(crate) enum EncryptionCmd {
    /// Encrypted entries, whether your identity works, and warnings
    /// (plaintext of marked entries, identity inside the project, ...).
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Re-encrypt every encrypted entry to the current recipients.
    Rekey {
        #[arg(long)]
        json: bool,
    },
    /// Check staged files (the pre-commit hook): exits 1 on plaintext of
    /// marked entries, identities, or store objects derived from encrypted
    /// entries.
    Check {
        /// Check the git index (required; the only mode).
        #[arg(long)]
        staged: bool,
        #[arg(long)]
        json: bool,
    },
    /// Generate an age X25519 identity file; prints its public key.
    Keygen {
        /// Where to write the identity (refuses to overwrite).
        #[arg(long)]
        out: Utf8PathBuf,
    },
}

#[derive(Subcommand)]
pub(crate) enum HookCmd {
    /// Install a git hook (only `pre-commit`).
    Install {
        hook: String,
        /// Replace an existing hook that is not helia's.
        #[arg(long)]
        force: bool,
    },
}

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("helia: {msg}");
    ExitCode::from(1)
}

fn cwd_path(s: &str) -> Utf8PathBuf {
    let p = Utf8PathBuf::from(s);
    if p.is_relative() {
        let cwd = std::env::current_dir().ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok()).unwrap_or_default();
        cwd.join(p)
    } else {
        p
    }
}

fn is_path(s: &str) -> bool {
    helia_crypt::is_encrypted_path(Utf8Path::new(s))
}

pub(crate) fn encrypt(cli: &Cli, a: &EncryptArgs) -> ExitCode {
    let mut f = match open(cli.root.as_deref()) {
        Ok(f) => f,
        Err(c) => return c,
    };
    if a.stdin {
        let [target] = a.ids.as_slice() else { return fail("--stdin takes exactly one entry ID or .hel.age path") };
        let mut text = String::new();
        if let Err(e) = std::io::stdin().read_to_string(&mut text) {
            return fail(format!("reading stdin: {e}"));
        }
        let path = if is_path(target) {
            cwd_path(target)
        } else {
            match f.entry_file(&EntryId::new(target)) {
                Some(p) if helia_crypt::is_encrypted_path(&p) => p,
                Some(p) => {
                    return fail(format!("`{target}` is not encrypted ({p}); run `helia encrypt {target}` first"));
                }
                None => return fail(format!("no entry `{target}`")),
            }
        };
        return match f.save_encrypted(&path, &text) {
            Ok(p) => {
                if a.json {
                    println!("{}", serde_json::json!({ "path": p }));
                } else {
                    println!("wrote {p}");
                }
                ExitCode::SUCCESS
            }
            Err(d) => fail(d.message),
        };
    }
    if a.ids.is_empty() && !a.marked {
        return fail("nothing to encrypt: give entry IDs or --marked");
    }
    let ids: Vec<EntryId> = a.ids.iter().map(EntryId::new).collect();
    match f.encrypt_entries(&ids, a.marked) {
        Ok(ch) => {
            if a.json {
                println!("{}", serde_json::to_string(&ch).unwrap());
            } else if ch.is_empty() {
                println!("nothing to encrypt");
            } else {
                for c in ch {
                    println!("encrypted {} -> {}", c.from, c.to);
                }
            }
            ExitCode::SUCCESS
        }
        Err(d) => {
            fail(format!("{}{}", d.message, d.notes.iter().map(|n| format!("\n  note: {n}")).collect::<String>()))
        }
    }
}

pub(crate) fn decrypt(cli: &Cli, a: &DecryptArgs) -> ExitCode {
    let mut f = match open(cli.root.as_deref()) {
        Ok(f) => f,
        Err(c) => return c,
    };
    let res = if is_path(&a.target) {
        let p = cwd_path(&a.target);
        if a.stdout {
            f.decrypt_file(&p)
        } else {
            match helia_crypt::encrypted_stem(&p) {
                Some(stem) => f.decrypt_entry(&EntryId::new(stem), true),
                None => return fail("bad path"),
            }
        }
    } else {
        f.decrypt_entry(&EntryId::new(&a.target), !a.stdout)
    };
    match res {
        Ok(text) if a.stdout => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Ok(_) => {
            println!("decrypted {} (plaintext is now on disk; do not commit it)", a.target);
            ExitCode::SUCCESS
        }
        Err(d) => fail(d.message),
    }
}

fn print_status(f: &mut Project, json: bool) -> ExitCode {
    let st = f.encryption_status();
    if json {
        println!("{}", serde_json::to_string(&st).unwrap());
        return ExitCode::SUCCESS;
    }
    println!("recipients: {}", if st.recipients.is_empty() { "(none)".into() } else { st.recipients.join(", ") });
    match (&st.identity, st.identity_ok) {
        (Some(p), true) => println!("identity: {p} (ok)"),
        (None, true) => println!("identity: passphrase ({})", helia_crypt::PASSPHRASE_ENV),
        (p, false) => println!(
            "identity: {} (unavailable: {})",
            p.as_deref().unwrap_or("none"),
            st.identity_error.as_deref().unwrap_or("?")
        ),
    }
    println!("{} encrypted entries", st.entries.len());
    for e in &st.entries {
        match (&e.title, &e.error) {
            (_, Some(err)) => println!("  {}  {}  [locked: {err}]", e.id, e.path),
            (Some(t), None) => println!("  {}  {}  {t}", e.id, e.path),
            (None, None) => println!("  {}  {}", e.id, e.path),
        }
    }
    for w in &st.warnings {
        println!("warning: {w}");
    }
    ExitCode::SUCCESS
}

pub(crate) fn encryption(cli: &Cli, cmd: &EncryptionCmd) -> ExitCode {
    if let EncryptionCmd::Keygen { out } = cmd {
        let out = cwd_path(out.as_str());
        if out.exists() {
            return fail(format!("{out} exists"));
        }
        let (text, public) = helia_crypt::generate_identity();
        if let Some(d) = out.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let r = o.open(&out).and_then(|mut fh| std::io::Write::write_all(&mut fh, text.as_bytes()));
        if let Err(e) = r {
            return fail(format!("{out}: {e}"));
        }
        println!("{public}");
        eprintln!("identity written to {out}; add the public key above to `[encryption] recipients`");
        return ExitCode::SUCCESS;
    }
    let mut f = match open(cli.root.as_deref()) {
        Ok(f) => f,
        Err(c) => return c,
    };
    match cmd {
        EncryptionCmd::Status { json } => print_status(&mut f, *json),
        EncryptionCmd::Rekey { json } => match f.encryption_rekey() {
            Ok(ch) if *json => {
                println!("{}", serde_json::to_string(&ch).unwrap());
                ExitCode::SUCCESS
            }
            Ok(ch) => {
                println!("re-encrypted {} entries", ch.len());
                ExitCode::SUCCESS
            }
            Err(d) => fail(d.message),
        },
        EncryptionCmd::Check { staged, json } => {
            if !staged {
                return fail("only `helia encryption check --staged` is supported");
            }
            let ck = f.encryption_check_staged();
            if *json {
                println!("{}", serde_json::to_string(&ck).unwrap());
            } else {
                for w in &ck.warnings {
                    eprintln!("helia: warning: {w}");
                }
                for v in &ck.violations {
                    eprintln!("helia: refusing to commit: {v}");
                }
            }
            if ck.violations.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        EncryptionCmd::Keygen { .. } => unreachable!(),
    }
}

pub(crate) fn hook(cli: &Cli, cmd: &HookCmd) -> ExitCode {
    let HookCmd::Install { hook, force } = cmd;
    if hook != "pre-commit" {
        return fail(format!("unknown hook `{hook}` (only pre-commit)"));
    }
    let f = match open(cli.root.as_deref()) {
        Ok(f) => f,
        Err(c) => return c,
    };
    match f.install_pre_commit_hook(*force) {
        Ok(p) => {
            println!("installed {p}");
            ExitCode::SUCCESS
        }
        Err(d) => fail(d.message),
    }
}
