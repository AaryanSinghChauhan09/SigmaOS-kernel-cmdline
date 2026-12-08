#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-kernel-cmdline: kernel command line parsing and editing.
//!
//! Parses `/proc/cmdline` (and any cmdline text) into key=value /
//! flag tokens, supports lookup/set/remove, serializes back
//! canonically, and can edit the `options` line of systemd-boot
//! `.conf` entries under a configurable entries dir
//! (`SIGMAOS_BOOT_ENTRIES_DIR` or `/boot/loader/entries`).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum CmdlineError {
    Io(std::io::Error),
    Parse(String),
    InvalidKey(String),
}

impl fmt::Display for CmdlineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::Parse(m) => write!(f, "cmdline parse error: {m}"),
            Self::InvalidKey(k) => write!(f, "invalid parameter name {k:?}"),
        }
    }
}

impl std::error::Error for CmdlineError {}

impl From<std::io::Error> for CmdlineError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Parsed kernel command line.
///
/// Preserves order; `BOOT_IMAGE` and other space-free values are kept
/// verbatim. Flags (no `=`) map to `Some("")`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cmdline {
    /// Ordered (key, Option<value>) pairs.
    pub params: Vec<(String, Option<String>)>,
}

fn valid_key(k: &str) -> bool {
    !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

impl Cmdline {
    /// Parse cmdline text. Tokens are whitespace-separated; the first
    /// token may be `BOOT_IMAGE=...`.
    pub fn parse(text: &str) -> Result<Self, CmdlineError> {
        let mut params = Vec::new();
        for tok in text.split_whitespace() {
            let (k, v) = match tok.split_once('=') {
                Some((k, v)) => (k, Some(v.to_string())),
                None => (tok, None),
            };
            if !valid_key(k) {
                return Err(CmdlineError::Parse(format!("bad token {tok:?}")));
            }
            params.push((k.to_string(), v));
        }
        Ok(Self { params })
    }

    /// Read `/proc/cmdline` (override path via `path` param for tests).
    pub fn from_proc(path: &Path) -> Result<Self, CmdlineError> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

    /// First value for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.as_deref())
    }

    /// Whether `key` appears at all (flag or key=value).
    pub fn has(&self, key: &str) -> bool {
        self.params.iter().any(|(k, _)| k == key)
    }

    /// Set or replace `key=value`. The first occurrence is updated
    /// in place (order preserved); duplicates are dropped; absent keys
    /// are appended.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), CmdlineError> {
        if !valid_key(key) {
            return Err(CmdlineError::InvalidKey(key.to_string()));
        }
        let mut placed = false;
        self.params.retain(|(k, _v)| {
            if k == key {
                if !placed {
                    placed = true;
                    return true; // keep slot; value overwritten below
                }
                return false; // drop duplicates
            }
            true
        });
        if let Some(slot) = self.params.iter_mut().find(|(k, _)| k == key) {
            slot.1 = Some(value.to_string());
        } else {
            self.params.push((key.to_string(), Some(value.to_string())));
        }
        Ok(())
    }

    /// Set a bare flag (no `=`), same in-place semantics as [`Self::set`].
    pub fn set_flag(&mut self, key: &str) -> Result<(), CmdlineError> {
        if !valid_key(key) {
            return Err(CmdlineError::InvalidKey(key.to_string()));
        }
        let mut placed = false;
        self.params.retain(|(k, _)| {
            if k == key {
                if placed {
                    return false;
                }
                placed = true;
            }
            true
        });
        if let Some(slot) = self.params.iter_mut().find(|(k, _)| k == key) {
            slot.1 = None;
        } else {
            self.params.push((key.to_string(), None));
        }
        Ok(())
    }

    /// Remove all occurrences of `key`.
    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.params.len();
        self.params.retain(|(k, _)| k != key);
        self.params.len() != before
    }

    /// Serialize back to cmdline text.
    pub fn render(&self) -> String {
        self.params
            .iter()
            .map(|(k, v)| match v {
                Some(val) => format!("{k}={val}"),
                None => k.clone(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// As a lookup map (first occurrence wins).
    pub fn map(&self) -> BTreeMap<String, Option<String>> {
        let mut m = BTreeMap::new();
        for (k, v) in &self.params {
            m.entry(k.clone()).or_insert_with(|| v.clone());
        }
        m
    }
}

/// Path to a systemd-boot entries dir.
pub fn default_entries_dir() -> PathBuf {
    std::env::var_os("SIGMAOS_BOOT_ENTRIES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/boot/loader/entries"))
}

/// Edit the `options` line of a boot entry `.conf` file: apply
/// `mutate` to its parsed cmdline and rewrite the file. Other keys
/// (title/linux/initrd) are preserved verbatim as lines.
pub fn edit_entry_options(
    path: &Path,
    mutate: impl FnOnce(&mut Cmdline) -> Result<(), CmdlineError>,
) -> Result<Cmdline, CmdlineError> {
    let text = std::fs::read_to_string(path)?;
    let mut out_lines: Vec<String> = Vec::new();
    let mut cmdline = Cmdline::default();
    let mut found_options = false;

    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('+');
        if line == "options" || line.starts_with("options ") || line.starts_with("options\t") {
            let opts = line["options".len()..].trim();
            cmdline = Cmdline::parse(opts)?;
            found_options = true;
            // Defer writing; will append at end in canonical position.
            continue;
        }
        // Preserve +marker and comments.
        out_lines.push(raw.to_string());
    }
    if !found_options {
        return Err(CmdlineError::Parse(format!(
            "{} has no options line",
            path.display()
        )));
    }
    mutate(&mut cmdline)?;
    out_lines.push(format!("options {}", cmdline.render()));
    std::fs::write(path, out_lines.join("\n") + "\n")?;
    Ok(cmdline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_real_cmdline() {
        let c = Cmdline::parse("BOOT_IMAGE=/boot/vmlinuz root=UUID=abc ro quiet splash").unwrap();
        assert_eq!(c.get("root"), Some("UUID=abc"));
        assert!(c.has("quiet"));
        assert!(c.get("quiet").is_none()); // flag, no value
    }

    #[test]
    fn test_set_remove() {
        let mut c = Cmdline::parse("ro quiet splash").unwrap();
        c.set("root", "UUID=xyz").unwrap();
        c.remove("splash");
        let r = c.render();
        assert!(r.contains("root=UUID=xyz"));
        assert!(r.contains("quiet"));
        assert!(!r.contains("splash"));
        // set replaces
        c.set("root", "UUID=other").unwrap();
        assert_eq!(c.get("root"), Some("UUID=other"));
    }

    #[test]
    fn test_bad_key_rejected() {
        let mut c = Cmdline::default();
        assert!(c.set("bad key", "x").is_err());
        assert!(c.set("", "x").is_err());
    }

    #[test]
    fn test_edit_entry_options() {
        let dir = std::env::temp_dir().join(format!("sigmaos-kcmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("test.conf");
        std::fs::write(
            &f,
            "title Test\nlinux /vmlinuz\ninitrd /initrd.img\noptions root=UUID=old ro quiet\n",
        )
        .unwrap();
        let c = edit_entry_options(&f, |c| {
            c.set("root", "UUID=new")?;
            c.set_flag("nomodeset")?;
            Ok(())
        })
        .unwrap();
        assert_eq!(c.get("root"), Some("UUID=new"));
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("title Test"));
        assert!(text.contains("linux /vmlinuz"));
        assert!(text.contains("options root=UUID=new ro quiet nomodeset"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_proc_cmdline_parse() {
        let dir = std::env::temp_dir().join(format!("sigmaos-kcmdp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("cmdline");
        std::fs::write(&f, "BOOT_IMAGE=/vmlinuz root=/dev/sda1 rw\n").unwrap();
        let c = Cmdline::from_proc(&f).unwrap();
        assert_eq!(c.get("root"), Some("/dev/sda1"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
