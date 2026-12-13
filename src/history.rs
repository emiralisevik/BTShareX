//! Upload / capture history stored as JSON lines (append-only, crash-safe, fast to load).

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryItem {
    pub id: u64,
    pub time: String,
    pub file_path: String,
    pub file_name: String,
    pub kind: String,
    pub url: String,
    pub short_url: String,
    pub thumbnail_url: String,
    pub deletion_url: String,
    pub host: String,
    pub width: u32,
    pub height: u32,
    pub size: u64,
    pub window_title: String,
    pub process: String,
    pub favorite: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

impl HistoryItem {
    pub fn is_image(&self) -> bool {
        self.kind == "Image" || crate::codec::is_image_ext(std::path::Path::new(&self.file_name).extension().and_then(|e| e.to_str()).unwrap_or(""))
    }
    pub fn is_video(&self) -> bool {
        self.kind == "Video" || crate::codec::is_video_ext(std::path::Path::new(&self.file_name).extension().and_then(|e| e.to_str()).unwrap_or(""))
    }
    pub fn best_url(&self) -> &str {
        if !self.short_url.is_empty() {
            &self.short_url
        } else {
            &self.url
        }
    }
}

pub struct History {
    path: PathBuf,
    state: Mutex<HistoryState>,
}

#[derive(Default)]
struct HistoryState {
    items: Vec<Arc<HistoryItem>>,
    loaded: bool,
    revision: u64,
}

impl History {
    pub fn new(path: PathBuf) -> Self {
        History { path, state: Mutex::new(HistoryState::default()) }
    }

    /// Loads lazily (first access) so startup never waits on a big history file.
    fn ensure_loaded(&self, state: &mut HistoryState) {
        if state.loaded {
            return;
        }
        state.loaded = true;
        if let Ok(file) = std::fs::File::open(&self.path) {
            let mut entries: Vec<Option<Arc<HistoryItem>>> = Vec::new();
            let mut positions = HashMap::new();
            let mut reader = BufReader::new(file);
            let mut line = Vec::new();
            while let Ok(1..) = reader.read_until(b'\n', &mut line) {
                let parsed = serde_json::from_slice::<HistoryItem>(&line);
                line.clear();
                let Ok(item) = parsed else { continue };
                if item.deleted {
                    if let Some(index) = positions.remove(&item.id) {
                        entries[index] = None;
                    }
                } else if let Some(index) = positions.get(&item.id) {
                    entries[*index] = Some(Arc::new(item));
                } else {
                    positions.insert(item.id, entries.len());
                    entries.push(Some(Arc::new(item)));
                }
            }
            state.items = entries.into_iter().flatten().collect();
        }
    }

    pub fn add(&self, mut item: HistoryItem) -> u64 {
        if item.id == 0 {
            item.id = rand::random();
        }
        if item.time.is_empty() {
            item.time = chrono::Local::now().to_rfc3339();
        }
        let id = item.id;
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state);
        self.append(&item);
        state.items.push(Arc::new(item));
        state.revision = state.revision.wrapping_add(1);
        id
    }

    pub fn update(&self, item: HistoryItem) {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state);
        self.append(&item);
        if let Some(x) = state.items.iter_mut().find(|x| x.id == item.id) {
            *x = Arc::new(item);
            state.revision = state.revision.wrapping_add(1);
        }
    }

    pub fn remove(&self, id: u64) {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state);
        let tomb = HistoryItem { id, deleted: true, ..Default::default() };
        self.append(&tomb);
        state.items.retain(|x| x.id != id);
        state.revision = state.revision.wrapping_add(1);
    }

    fn append(&self, item: &HistoryItem) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            if let Ok(s) = serde_json::to_string(item) {
                let _ = writeln!(f, "{s}");
            }
        }
    }

    /// Newest first, filtered by a case-insensitive search over names/urls/titles.
    pub fn list_if_changed(
        &self,
        revision: Option<u64>,
        filter: &str,
        matches_kind: impl Fn(&HistoryItem) -> bool,
    ) -> Option<(u64, Arc<[Arc<HistoryItem>]>)> {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state);
        if revision == Some(state.revision) {
            return None;
        }
        let f = filter.to_lowercase();
        let items = state.items
            .iter()
            .rev()
            .filter(|i| matches_kind(i))
            .filter(|i| f.is_empty() || [&i.file_name, &i.url, &i.window_title, &i.process, &i.host, &i.time].iter().any(|s| s.to_lowercase().contains(&f)))
            .cloned()
            .collect();
        Some((state.revision, items))
    }

    /// Rewrites the file compactly (drops tombstones/duplicates) and enforces a max size.
    pub fn compact(&self, max_items: usize) {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state);
        if max_items > 0 && state.items.len() > max_items {
            let n = state.items.len() - max_items;
            state.items.drain(..n);
            state.revision = state.revision.wrapping_add(1);
        }
        let mut s = String::new();
        for it in &state.items {
            if let Ok(j) = serde_json::to_string(it.as_ref()) {
                s.push_str(&j);
                s.push('\n');
            }
        }
        let tmp = self.path.with_extension("jsonl.tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(tmp, &self.path);
        }
    }

    pub fn clear(&self) {
        let mut state = self.state.lock();
        state.items.clear();
        state.loaded = true;
        state.revision = state.revision.wrapping_add(1);
        let _ = std::fs::write(&self.path, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_keeps_order_through_updates_deletes_and_reinserts() {
        let path = std::env::temp_dir().join(format!("btsharex-history-{:016x}.jsonl", rand::random::<u64>()));
        std::fs::write(&path, concat!(
            "{\"id\":1,\"file_name\":\"before\"}\r\n",
            "{\"id\":2,\"file_name\":\"original\"}\n",
            "{\"id\":3,\"file_name\":\"unchanged\"}\n",
            "{\"id\":2,\"file_name\":\"updated\"}\n",
            "{\"id\":1,\"deleted\":true}\n",
            "{\"id\":5\n",
            "{\"id\":4,\"deleted\":true}\n",
            "{\"id\":1,\"file_name\":\"restored\"}\n",
        )).unwrap();
        let history = History::new(path.clone());

        let (revision, items) = history.list_if_changed(None, "", |_| true).unwrap();
        let names: Vec<_> = items.iter().map(|item| item.file_name.as_str()).collect();
        assert_eq!(names, ["restored", "unchanged", "updated"]);
        assert!(history.list_if_changed(Some(revision), "", |_| true).is_none());

        history.remove(3);
        let (_, updated) = history.list_if_changed(Some(revision), "", |_| true).unwrap();
        assert_eq!(updated.len(), 2);
        assert_eq!(items.len(), 3);
        assert!(Arc::ptr_eq(&items[2], &updated[1]));
        std::fs::remove_file(path).unwrap();
    }
}
