use crate::config::TEMP_PREFIX;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Adapted from gpui-omarchy's palette watcher.
pub struct FolderWatcher {
    watcher: RecommendedWatcher,
    changes: async_channel::Receiver<()>,
    folders: Vec<PathBuf>,
    armed: BTreeMap<PathBuf, Identity>,
    parents: bool,
}

type Identity = (u64, u64, Option<SystemTime>);

impl FolderWatcher {
    pub fn new(folders: Vec<PathBuf>, parents: bool) -> notify::Result<Self> {
        let (sender, changes) = async_channel::bounded(1);
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if !matches!(&event, Ok(event) if is_noise(event)) {
                let _ = sender.try_send(());
            }
        })?;
        let mut watcher = Self {
            watcher,
            changes,
            folders,
            armed: BTreeMap::new(),
            parents,
        };
        watcher.arm();
        Ok(watcher)
    }

    pub async fn changed<Settled: Future>(&mut self, settle: impl FnOnce() -> Settled) {
        let _ = self.changes.recv().await;
        settle().await;
        while self.changes.try_recv().is_ok() {}
        self.arm();
    }

    fn arm(&mut self) {
        let mut wanted = BTreeMap::new();
        for folder in &self.folders {
            if !self.parents {
                if folder.is_dir() {
                    add_folder(folder, &mut wanted);
                }
                continue;
            }
            let Some(nearest) = folder.ancestors().find(|path| path.is_dir()) else {
                continue;
            };
            add_folder(nearest, &mut wanted);
            if nearest == folder
                && let Some(parent) = nearest.parent()
            {
                add_folder(parent, &mut wanted);
            }
        }
        self.armed.retain(|path, identity| {
            let unchanged = wanted.get(path) == Some(identity);
            if !unchanged {
                let _ = self.watcher.unwatch(path);
            }
            unchanged
        });
        for (path, identity) in wanted {
            if !self.armed.contains_key(&path) {
                match self.watcher.watch(&path, RecursiveMode::NonRecursive) {
                    Ok(()) => {
                        self.armed.insert(path, identity);
                    }
                    Err(error) => eprintln!("camping: can't watch {}: {error}", path.display()),
                }
            }
        }
    }
}

fn is_noise(event: &notify::Event) -> bool {
    let saving = |path: &PathBuf| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(TEMP_PREFIX))
    };
    event.kind.is_access() || (!event.paths.is_empty() && event.paths.iter().all(saving))
}

fn add_folder(path: &Path, folders: &mut BTreeMap<PathBuf, Identity>) {
    if let Ok(path) = fs::canonicalize(path)
        && let Ok(metadata) = fs::metadata(&path)
    {
        folders.insert(
            path,
            (metadata.dev(), metadata.ino(), metadata.created().ok()),
        );
    }
}
