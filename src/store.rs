//! On-disk profile: bookmarks, history and the last session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

const MAX_HISTORY: usize = 5000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    pub title: String,
    pub url: String,
    pub time: u64,
    pub count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub tabs: Vec<Bookmark>,
    pub active: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub search_url: String,
    pub block_trackers: bool,
    pub show_bookmarks_bar: bool,
    pub restore_session: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search_url: "https://duckduckgo.com/html/?q=%s".into(),
            block_trackers: true,
            show_bookmarks_bar: true,
            restore_session: true,
        }
    }
}

pub struct Store {
    /// `None` in private mode: nothing is written.
    dir: Option<PathBuf>,
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    /// Oldest first; one entry per URL.
    pub history: Vec<Visit>,
    history_dirty: bool,
}

impl Store {
    pub fn open(dir: Option<PathBuf>) -> Self {
        fn load<T: DeserializeOwned + Default>(dir: &Option<PathBuf>, name: &str) -> T {
            dir.as_deref().map(|d| read_json(&d.join(name))).unwrap_or_default()
        }
        Self {
            settings: load(&dir, "settings.json"),
            bookmarks: load(&dir, "bookmarks.json"),
            history: load(&dir, "history.json"),
            history_dirty: false,
            dir,
        }
    }

    pub fn is_private(&self) -> bool {
        self.dir.is_none()
    }

    pub fn load_session(&self) -> Session {
        self.dir
            .as_deref()
            .map(|d| read_json(&d.join("session.json")))
            .unwrap_or_default()
    }

    pub fn save_session(&self, session: &Session) {
        self.save("session.json", session);
    }

    pub fn save_settings(&self) {
        self.save("settings.json", &self.settings);
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }

    pub fn toggle_bookmark(&mut self, title: &str, url: &str) {
        if self.is_bookmarked(url) {
            self.bookmarks.retain(|b| b.url != url);
        } else {
            self.bookmarks.push(Bookmark {
                title: title.into(),
                url: url.into(),
            });
        }
        self.save("bookmarks.json", &self.bookmarks);
    }

    pub fn record_visit(&mut self, title: &str, url: &str) {
        if self.is_private() || !(url.starts_with("http://") || url.starts_with("https://")) {
            return;
        }
        let count = match self.history.iter().rposition(|v| v.url == url) {
            Some(index) => self.history.remove(index).count,
            None => 0,
        };
        self.history.push(Visit {
            title: title.into(),
            url: url.into(),
            time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            count: count + 1,
        });
        if self.history.len() > MAX_HISTORY {
            self.history.drain(..self.history.len() - MAX_HISTORY);
        }
        self.history_dirty = true;
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_dirty = true;
        self.flush();
    }

    /// Write history if it changed. Called occasionally rather than on every visit.
    pub fn flush(&mut self) {
        if std::mem::take(&mut self.history_dirty) {
            self.save("history.json", &self.history);
        }
    }

    /// Bookmarks and history entries matching every word of `query`, best first.
    pub fn suggest(&self, query: &str, limit: usize) -> Vec<Bookmark> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return vec![];
        }
        let score = |title: &str, url: &str, base: u32| {
            let (title, lower_url) = (title.to_lowercase(), url.to_lowercase());
            if !words.iter().all(|w| title.contains(w) || lower_url.contains(w)) {
                return None;
            }
            let host = lower_url.split("://").nth(1).unwrap_or(&lower_url);
            let host = host.strip_prefix("www.").unwrap_or(host);
            let prefix = if host.starts_with(&words[0]) { 1000 } else { 0 };
            Some(base + prefix)
        };
        let mut found: HashMap<&str, (u32, &str)> = HashMap::new();
        for v in &self.history {
            if let Some(s) = score(&v.title, &v.url, v.count.min(200)) {
                found.insert(&v.url, (s, &v.title));
            }
        }
        for b in &self.bookmarks {
            if let Some(s) = score(&b.title, &b.url, 300) {
                let entry = found.entry(&b.url).or_insert((0, &b.title));
                entry.0 += s;
            }
        }
        let mut found: Vec<_> = found.into_iter().collect();
        found.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.len().cmp(&b.0.len())).then(a.0.cmp(b.0)));
        found
            .into_iter()
            .take(limit)
            .map(|(url, (_, title))| Bookmark {
                title: title.into(),
                url: url.into(),
            })
            .collect()
    }

    /// Most visited pages, one per host.
    pub fn top_sites(&self, limit: usize) -> Vec<Bookmark> {
        let mut visits: Vec<&Visit> = self.history.iter().collect();
        visits.sort_by(|a, b| b.count.cmp(&a.count).then(b.time.cmp(&a.time)));
        let mut hosts = std::collections::HashSet::new();
        visits
            .into_iter()
            .filter(|v| hosts.insert(v.url.split('/').nth(2).unwrap_or_default().to_owned()))
            .take(limit)
            .map(|v| Bookmark {
                title: v.title.clone(),
                url: v.url.clone(),
            })
            .collect()
    }

    fn save<T: Serialize + ?Sized>(&self, name: &str, value: &T) {
        if let Some(dir) = &self.dir
            && let Err(error) = write_json(&dir.join(name), value)
        {
            eprintln!("ferrite: could not save {name}: {error}");
        }
    }
}

fn read_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = fs::read(path) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        // Keep the unreadable file so the next save does not destroy it.
        eprintln!("ferrite: {} is damaged: {error}", path.display());
        let _ = fs::rename(path, path.with_extension("json.bad"));
        T::default()
    })
}

/// Write to a temporary file first so a crash cannot leave a half-written profile.
fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec(value)?)?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("ferrite-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Store::open(Some(dir))
    }

    #[test]
    fn profile_round_trips() {
        let mut s = store("roundtrip");
        s.record_visit("Rust", "https://www.rust-lang.org/");
        s.record_visit("Rust", "https://www.rust-lang.org/");
        s.toggle_bookmark("Servo", "https://servo.org/");
        s.flush();
        let again = Store::open(s.dir.clone());
        assert_eq!(again.history.len(), 1);
        assert_eq!(again.history[0].count, 2);
        assert!(again.is_bookmarked("https://servo.org/"));
    }

    #[test]
    fn damaged_file_is_kept_aside() {
        let s = store("damaged");
        let dir = s.dir.clone().unwrap();
        fs::write(dir.join("bookmarks.json"), "{nope").unwrap();
        assert!(Store::open(Some(dir.clone())).bookmarks.is_empty());
        assert!(dir.join("bookmarks.json.bad").exists());
    }

    #[test]
    fn suggestions_prefer_host_prefix() {
        let mut s = store("suggest");
        for _ in 0..50 {
            s.record_visit("About rust", "https://example.com/rust");
        }
        s.record_visit("Rust", "https://www.rust-lang.org/");
        let found = s.suggest("rust", 5);
        assert_eq!(found[0].url, "https://www.rust-lang.org/");
        assert_eq!(found.len(), 2);
        assert!(s.suggest("rust zebra", 5).is_empty());
    }

    #[test]
    fn private_mode_records_nothing() {
        let mut s = Store::open(None);
        s.record_visit("Rust", "https://www.rust-lang.org/");
        assert!(s.history.is_empty());
    }
}
