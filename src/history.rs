//! Upload / capture history stored as JSON lines (append-only, crash-safe, fast to load).

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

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
    items: Mutex<Vec<HistoryItem>>,
    loaded: Mutex<bool>,
}

impl History {
    pub fn new(path: PathBuf) -> Self {
        History { path, items: Mutex::new(Vec::new()), loaded: Mutex::new(false) }
    }

    /// Loads lazily (first access) so startup never waits on a big history file.
    fn ensure_loaded(&self) {
        let mut l = self.loaded.lock();
        if *l {
            return;
        }
        *l = true;
        if let Ok(s) = std::fs::read_to_string(&self.path) {
            let mut v: Vec<HistoryItem> = Vec::new();
            for line in s.lines() {
                if let Ok(it) = serde_json::from_str::<HistoryItem>(line) {
                    if it.deleted {
                        v.retain(|x| x.id != it.id);
                    } else if let Some(pos) = v.iter().position(|x| x.id == it.id) {
                        v[pos] = it;
                    } else {
                        v.push(it);
                    }
                }
            }
            *self.items.lock() = v;
        }
    }

    pub fn add(&self, mut item: HistoryItem) -> u64 {
        self.ensure_loaded();
        if item.id == 0 {
            item.id = rand::random();
        }
        if item.time.is_empty() {
            item.time = chrono::Local::now().to_rfc3339();
        }
        self.append(&item);
        let id = item.id;
        self.items.lock().push(item);
        id
    }

    pub fn update(&self, item: HistoryItem) {
        self.ensure_loaded();
        self.append(&item);
        let mut v = self.items.lock();
        if let Some(x) = v.iter_mut().find(|x| x.id == item.id) {
            *x = item;
        }
    }

    pub fn remove(&self, id: u64) {
        self.ensure_loaded();
        let tomb = HistoryItem { id, deleted: true, ..Default::default() };
        self.append(&tomb);
        self.items.lock().retain(|x| x.id != id);
    }

    fn append(&self, item: &HistoryItem) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            if let Ok(s) = serde_json::to_string(item) {
                let _ = writeln!(f, "{s}");
            }
        }
    }

    /// Newest first, filtered by a case-insensitive search over names/urls/titles.
    pub fn list(&self, filter: &str, images_only: bool) -> Vec<HistoryItem> {
        self.ensure_loaded();
        let f = filter.to_lowercase();
        self.items
            .lock()
            .iter()
            .rev()
            .filter(|i| !images_only || i.is_image())
            .filter(|i| f.is_empty() || [&i.file_name, &i.url, &i.window_title, &i.process, &i.host, &i.time].iter().any(|s| s.to_lowercase().contains(&f)))
            .cloned()
            .collect()
    }

    /// Rewrites the file compactly (drops tombstones/duplicates) and enforces a max size.
    pub fn compact(&self, max_items: usize) {
        self.ensure_loaded();
        let mut v = self.items.lock();
        if max_items > 0 && v.len() > max_items {
            let n = v.len() - max_items;
            v.drain(..n);
        }
        let mut s = String::new();
        for it in v.iter() {
            if let Ok(j) = serde_json::to_string(it) {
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
        self.items.lock().clear();
        *self.loaded.lock() = true;
        let _ = std::fs::write(&self.path, "");
    }
}
