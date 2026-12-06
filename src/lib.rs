// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-kernel-cmdline: kernel cmdline component model.
//!
//! Real implementation: kernels, events, validation, deterministic storage.
//! Replaces the placeholder stub.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kernel {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub subject: String,
    pub detail: String,
    pub timestamp: u64,
}

#[derive(Debug)]
pub enum KernelCmdlineError {
    EmptyKernelName,
    DuplicateKernel(String),
    EmptyEventSubject,
    /// Filesystem failure during store persistence.
    Io(std::io::Error),
    /// A malformed line in the store file (1-based line number).
    CorruptLine(usize),
}

impl fmt::Display for KernelCmdlineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyKernelName => write!(f, "kernel name must not be empty"),
            Self::DuplicateKernel(id) => write!(f, "duplicate kernel {:?}", id),
            Self::EmptyEventSubject => write!(f, "event subject must not be empty"),
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::CorruptLine(n) => write!(f, "corrupt store line {n}"),
        }
    }
}

impl std::error::Error for KernelCmdlineError {}

pub struct KernelCmdline {
    pub name: String,
    kernels: BTreeMap<String, Kernel>,
    events: BTreeMap<String, Event>,
}

impl KernelCmdline {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kernels: BTreeMap::new(),
            events: BTreeMap::new(),
        }
    }

    pub fn add_kernel(&mut self, item: Kernel) -> Result<(), KernelCmdlineError> {
        if item.name.trim().is_empty() {
            return Err(KernelCmdlineError::EmptyKernelName);
        }
        let id = item.id.clone();
        if self.kernels.contains_key(&id) {
            return Err(KernelCmdlineError::DuplicateKernel(id.clone()));
        }
        self.kernels.insert(id, item);
        Ok(())
    }

    pub fn kernel_count(&self) -> usize {
        self.kernels.len()
    }

    pub fn get_kernel(&self, id: &str) -> Option<&Kernel> {
        self.kernels.get(id)
    }

    pub fn add_event(&mut self, event: Event) -> Result<(), KernelCmdlineError> {
        if event.subject.trim().is_empty() {
            return Err(KernelCmdlineError::EmptyEventSubject);
        }
        self.events.insert(event.id.clone(), event);
        Ok(())
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn get_event(&self, id: &str) -> Option<&Event> {
        self.events.get(id)
    }

    /// Iterate over stored kernels in id order.
    pub fn kernels(&self) -> impl Iterator<Item = &Kernel> {
        self.kernels.values()
    }

    /// Iterate over recorded events in id order.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.events.values()
    }

    /// Persist kernels and events to `path` in a tab-separated text
    /// format. Field tabs/newlines are flattened to spaces on write.
    pub fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        let flat = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        let mut out = String::new();
        for m in self.kernels.values() {
            out.push_str(&format!(
                "M\t{}\t{}\t{}\t{}\n",
                flat(&m.id),
                flat(&m.name),
                flat(&m.kind),
                flat(&m.detail)
            ));
        }
        for e in self.events.values() {
            out.push_str(&format!(
                "E\t{}\t{}\t{}\t{}\n",
                flat(&e.id),
                flat(&e.subject),
                flat(&e.detail),
                e.timestamp
            ));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, out)
    }

    /// Load kernels and events previously written by
    /// [`KernelCmdline::save_to`]. A missing file yields an empty store;
    /// malformed lines are rejected.
    pub fn load_from(path: &std::path::Path) -> Result<Self, KernelCmdlineError> {
        let mut store = Self::new("default");
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(e) => return Err(KernelCmdlineError::Io(e)),
        };
        for (lineno, line) in text.lines().enumerate() {
            let bad = || KernelCmdlineError::CorruptLine(lineno + 1);
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                ["M", id, name, kind, detail] => {
                    store
                        .add_kernel(Kernel {
                            id: (*id).into(),
                            name: (*name).into(),
                            kind: (*kind).into(),
                            detail: (*detail).into(),
                        })
                        .map_err(|_| bad())?;
                }
                ["E", id, subject, detail, ts] => {
                    let timestamp = ts.parse::<u64>().map_err(|_| bad())?;
                    store
                        .add_event(Event {
                            id: (*id).into(),
                            subject: (*subject).into(),
                            detail: (*detail).into(),
                            timestamp,
                        })
                        .map_err(|_| bad())?;
                }
                _ => return Err(bad()),
            }
        }
        Ok(store)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_kernel(id: &str, name: &str) -> Kernel {
        Kernel {
            id: id.into(),
            name: name.into(),
            kind: "default".into(),
            detail: String::new(),
        }
    }

    #[test]
    fn test_create() {
        let m = KernelCmdline::new("KernelCmdline");
        assert_eq!(m.name, "KernelCmdline");
        assert_eq!(m.kernel_count(), 0);
        assert_eq!(m.event_count(), 0);
    }

    #[test]
    fn test_add_kernel() {
        let mut m = KernelCmdline::new("KernelCmdline");
        m.add_kernel(sample_kernel("a1", "Alpha")).unwrap();
        assert_eq!(m.kernel_count(), 1);
        assert!(m.get_kernel("a1").is_some());
    }

    #[test]
    fn test_empty_name_rejected() {
        let mut m = KernelCmdline::new("KernelCmdline");
        assert!(m.add_kernel(sample_kernel("x", "   ")).is_err());
    }

    #[test]
    fn test_duplicate_rejected() {
        let mut m = KernelCmdline::new("KernelCmdline");
        m.add_kernel(sample_kernel("x", "One")).unwrap();
        assert!(m.add_kernel(sample_kernel("x", "Two")).is_err());
    }

    #[test]
    fn test_event_validation() {
        let mut m = KernelCmdline::new("KernelCmdline");
        let bad = Event {
            id: "e1".into(),
            subject: "".into(),
            detail: String::new(),
            timestamp: 0,
        };
        assert!(m.add_event(bad).is_err());
        let good = Event {
            id: "e1".into(),
            subject: "boot".into(),
            detail: String::new(),
            timestamp: 1,
        };
        m.add_event(good).unwrap();
        assert_eq!(m.event_count(), 1);
    }
}
