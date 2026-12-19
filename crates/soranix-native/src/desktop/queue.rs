use rand::seq::SliceRandom;
use std::path::Path;
use url::Url;

#[derive(Clone, Debug)]
pub struct Track {
    pub service: usize,
    pub id: String,
    pub kind: String,
    pub artist: String,
    pub album: String,
    pub dur: u64,
    pub title: String,
    pub cover: String,
    pub uri: Url,
}

impl Track {
    pub fn empty() -> Self {
        Self {
            service: 0,
            id: String::new(),
            kind: "track".into(),
            artist: String::new(),
            album: String::new(),
            dur: 0,
            title: String::new(),
            cover: String::new(),
            uri: Url::parse("about:blank").unwrap(),
        }
    }
    pub fn key(&self) -> Option<String> {
        if self.service != 0 {
            Some(format!("{}:{}", self.service, self.id))
        } else if self.uri.scheme() == "file" {
            Some(self.uri.to_string())
        } else {
            None
        }
    }
    pub fn label(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} – {}", self.artist, self.title)
        }
    }
    pub fn file(path: &Path) -> Option<Self> {
        let title = path.file_name()?.to_string_lossy().into_owned();
        Some(Self {
            title,
            uri: Url::from_file_path(path).ok()?,
            ..Self::empty()
        })
    }
    pub fn stream(input: &str) -> Option<Self> {
        let uri = Url::parse(input.trim()).ok()?;
        if !matches!(uri.scheme(), "https" | "http")
            || !uri.username().is_empty()
            || uri.password().is_some()
        {
            return None;
        }
        Some(Self {
            title: uri.host_str()?.into(),
            uri,
            ..Self::empty()
        })
    }
}

#[derive(Default)]
pub struct Queue {
    pub tracks: Vec<Track>,
    order: Vec<usize>,
    cursor: usize,
    pub repeat: bool,
    pub shuffle: bool,
}
impl Queue {
    pub fn index(&self) -> Option<usize> {
        self.order.get(self.cursor).copied()
    }
    pub fn current(&self) -> Option<&Track> {
        self.tracks.get(self.index()?)
    }
    pub fn replace(&mut self, tracks: Vec<Track>) {
        self.tracks = tracks;
        self.order = (0..self.tracks.len()).collect();
        self.cursor = 0;
        if self.shuffle {
            self.order.shuffle(&mut rand::thread_rng());
        }
    }
    pub fn append(&mut self, tracks: Vec<Track>) {
        let start = self.tracks.len();
        self.tracks.extend(tracks);
        self.order.extend(start..self.tracks.len());
        if self.shuffle {
            self.order[start..].shuffle(&mut rand::thread_rng());
        }
    }
    pub fn upcoming(&self) -> &[usize] {
        self.order.get(self.cursor + 1..).unwrap_or_default()
    }
    pub fn select(&mut self, row: usize) {
        if let Some(pos) = self.order.iter().position(|&i| i == row) {
            self.cursor = pos
        }
    }
    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        let Some(index) = self.index() else { return };
        if self.shuffle {
            self.order.swap(0, self.cursor);
            self.order[1..].shuffle(&mut rand::thread_rng());
            self.cursor = 0;
        } else {
            self.order.sort_unstable();
            self.cursor = index;
        }
    }
    // Manual navigation wraps. End-of-track wraps only with repeat enabled.
    pub fn advance(&mut self, backwards: bool, automatic: bool) -> bool {
        let n = self.order.len();
        if n == 0 || (automatic && !self.repeat && self.cursor + 1 == n) {
            return false;
        }
        self.cursor = (self.cursor + if backwards { n - 1 } else { 1 }) % n;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tracks() -> Vec<Track> {
        (0..4)
            .map(|n| Track::file(Path::new(&format!("/track {n}.wav"))).unwrap())
            .collect()
    }
    #[test]
    fn end_and_repeat() {
        let mut q = Queue::default();
        assert!(!q.advance(true, false));
        q.replace(tracks());
        q.advance(true, false);
        assert_eq!(q.index(), Some(3));
        assert!(!q.advance(false, true));
        q.repeat = true;
        assert!(q.advance(false, true));
        assert_eq!(q.index(), Some(0));
    }
    #[test]
    fn shuffle_preserves_current_and_visits_every_track() {
        let mut q = Queue::default();
        q.replace(tracks());
        q.select(2);
        q.toggle_shuffle();
        assert_eq!(q.index(), Some(2));
        let mut seen = vec![2];
        while q.advance(false, true) {
            seen.push(q.index().unwrap())
        }
        seen.sort();
        assert_eq!(seen, vec![0, 1, 2, 3]);
        let last = q.index();
        q.toggle_shuffle();
        assert_eq!(q.index(), last);
    }
    #[test]
    fn stream_uses_only_http_and_redacts_query() {
        assert!(Track::stream("file:///tmp/foo").is_none());
        assert!(Track::stream("https://user:pass@example.com/").is_none());
        assert_eq!(
            Track::stream("https://example.com/live?key=private")
                .unwrap()
                .title,
            "example.com"
        );
    }
}
