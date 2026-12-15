#![forbid(unsafe_code)]
//! SigmaOS-kernel-cmdline — kernel cmdline CLI.
//!
//! Commands:
//!   cmdline show                 Parse and display /proc/cmdline
//!   cmdline get KEY              Print value of KEY (flags print KEY)
//!   cmdline has KEY              Exit 0 if KEY present
//!   cmdline set KEY VALUE        Edit options in boot entry file
//!   cmdline set-flag KEY         Add bare flag to boot entry
//!   cmdline remove KEY           Remove KEY from boot entry
//!
//! Boot entry: --entry FILE or first *.conf in
//! $SIGMAOS_BOOT_ENTRIES_DIR (default /boot/loader/entries).

use std::path::PathBuf;
use std::process::ExitCode;

use kernel_cmdline::{default_entries_dir, edit_entry_options, Cmdline};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-kernel-cmdline: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-kernel-cmdline <command> [--entry FILE]\n\
         \n\
         commands:\n\
         \x20 show\n\
         \x20 get KEY\n\
         \x20 has KEY\n\
         \x20 set KEY VALUE      (edits boot entry options)\n\
         \x20 set-flag KEY\n\
         \x20 remove KEY";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    for (i, a) in args.iter().enumerate() {
        if a == flag {
            return args.get(i + 1).cloned();
        }
    }
    None
}

fn positional(args: &[String]) -> Vec<&str> {
    let mut skip = false;
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        if a == "--entry" {
            skip = true;
            continue;
        }
        if a.starts_with('-') {
            continue;
        }
        let _ = i;
        out.push(a.as_str());
    }
    out
}

fn entry_path(args: &[String]) -> Result<PathBuf, String> {
    if let Some(f) = flag_value(args, "--entry") {
        return Ok(PathBuf::from(f));
    }
    let dir = default_entries_dir();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| format!("read {}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("conf"))
        .collect();
    files.sort();
    files
        .into_iter()
        .next()
        .ok_or_else(|| format!("no .conf entries in {}", dir.display()))
}

fn proc_cmdline() -> Result<Cmdline, String> {
    Cmdline::from_proc(std::path::Path::new("/proc/cmdline")).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        help();
    }
    let pos = positional(&args[1..]);

    match args[0].as_str() {
        "show" => match proc_cmdline() {
            Ok(c) => {
                for (k, v) in &c.params {
                    match v {
                        Some(val) => println!("{k}={val}"),
                        None => println!("{k}"),
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "get" => {
            let Some(key) = pos.first() else { usage() };
            match proc_cmdline() {
                Ok(c) => match c.get(key) {
                    Some(v) => {
                        println!("{v}");
                        ExitCode::SUCCESS
                    }
                    None => {
                        if c.has(key) {
                            println!("{key}");
                            ExitCode::SUCCESS
                        } else {
                            fail(format_args!("{key} not in cmdline"))
                        }
                    }
                },
                Err(e) => fail(e),
            }
        }
        "has" => {
            let Some(key) = pos.first() else { usage() };
            match proc_cmdline() {
                Ok(c) => {
                    if c.has(key) {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(1)
                    }
                }
                Err(e) => fail(e),
            }
        }
        "set" | "set-flag" | "remove" => {
            let path = match entry_path(&args) {
                Ok(p) => p,
                Err(e) => return fail(e),
            };
            let cmd = args[0].as_str();
            let key = pos.first().copied().unwrap_or("");
            let val = pos.get(1).copied().unwrap_or("");
            if key.is_empty() {
                return fail("missing KEY");
            }
            match edit_entry_options(&path, |c| match cmd {
                "set" => {
                    if val.is_empty() {
                        return Err(kernel_cmdline::CmdlineError::Parse(
                            "set needs VALUE".into(),
                        ));
                    }
                    c.set(key, val)
                }
                "set-flag" => c.set_flag(key),
                "remove" => {
                    c.remove(key);
                    Ok(())
                }
                _ => unreachable!(),
            }) {
                Ok(c) => {
                    println!("updated {} → {}", path.display(), c.render());
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        _ => usage(),
    }
}
