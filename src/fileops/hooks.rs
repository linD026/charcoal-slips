//! Workspace file lifecycle hook API (`FileOpHook`).
//!
//! Decouples caches and background indexers from concrete file mutations (`save`,
//! `create`, `delete`, `build`, `replace`, config changes) so subsystems refresh on
//! persisted events instead of polling or re-indexing while typing.

use std::path::Path;

/// Lifecycle event emitted when workspace files or build settings change on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileEventKind {
    Saved,
    Created,
    Deleted,
    Built,
    WorkspaceChanged,
    ExternalModified,
}

/// Payload delivered to every [`FileOpHook`] listener via [`dispatch_file_hooks`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileEvent<'a> {
    pub kind: FileEventKind,
    pub path: Option<&'a Path>,
    pub working_dir: &'a Path,
}

impl FileEvent<'_> {
    /// Returns `true` when `path` matches any extension in `exts` (or when no file path
    /// is attached, or the event affects the workspace broadly such as `Deleted`/`Built`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn affects_extensions(&self, exts: &[&str]) -> bool {
        if matches!(
            self.kind,
            FileEventKind::Deleted
                | FileEventKind::Built
                | FileEventKind::WorkspaceChanged
                | FileEventKind::ExternalModified
        ) {
            return true;
        }
        let Some(p) = self.path else {
            return true;
        };
        if p.is_dir() {
            return true;
        }
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| exts.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed)))
    }
}

/// Hook implemented by workspace caches and indexers subscribing to file lifecycle events.
pub trait FileOpHook {
    /// Invoked whenever a workspace file is saved, created, deleted, built, or reconfigured.
    fn on_file_event(&mut self, event: &FileEvent<'_>);
}

/// Broadcasts `event` to all registered `hooks`.
pub fn dispatch_file_hooks(event: &FileEvent<'_>, hooks: &mut [&mut dyn FileOpHook]) {
    for hook in hooks {
        hook.on_file_event(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestHook {
        events: usize,
        bib_hits: usize,
    }

    impl FileOpHook for TestHook {
        fn on_file_event(&mut self, event: &FileEvent<'_>) {
            self.events += 1;
            if event.affects_extensions(&["bib"]) {
                self.bib_hits += 1;
            }
        }
    }

    #[test]
    fn dispatches_events_and_filters_extensions() {
        let mut h = TestHook {
            events: 0,
            bib_hits: 0,
        };
        let tex_ev = FileEvent {
            kind: FileEventKind::Saved,
            path: Some(Path::new("main.tex")),
            working_dir: Path::new("."),
        };
        dispatch_file_hooks(&tex_ev, &mut [&mut h]);
        assert_eq!(h.events, 1);
        assert_eq!(h.bib_hits, 0);

        let bib_ev = FileEvent {
            kind: FileEventKind::Saved,
            path: Some(Path::new("refs.bib")),
            working_dir: Path::new("."),
        };
        dispatch_file_hooks(&bib_ev, &mut [&mut h]);
        assert_eq!(h.events, 2);
        assert_eq!(h.bib_hits, 1);
    }
}
