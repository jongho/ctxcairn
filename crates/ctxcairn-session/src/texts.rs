//! Text index for filtering and search — author and subject per commit.
//!
//! Not built when opening the graph. Built once on first filter or search use and held alongside the
//! history. Every commit body has to be decoded, so reading is split across threads. While history is
//! still being read, each larger history reuses the text of the one before and reads only the new commits.

use std::sync::Arc;

use ctxcairn_graph::History;
use unicode_normalization::UnicodeNormalization;

/// The form text is compared in: composed (NFC) and lowercased. The same letters can be stored composed or decomposed
/// — Hangul syllables or accented letters written on macOS often come decomposed (NFD) — and look the same on screen.
/// Folding both the index and the query keeps them matching.
pub fn fold(text: &str) -> String {
    text.nfc().collect::<String>().to_lowercase()
}

pub struct Texts {
    /// Author name, folded (see [`fold`]).
    author: Vec<Arc<str>>,
    /// Subject, folded.
    subject: Vec<Arc<str>>,
}

impl Texts {
    /// `seed` is an earlier history with its text index; commits found there aren't read again.
    pub fn build(repo: &gix::ThreadSafeRepository, history: &History, seed: Option<(&History, &Texts)>) -> Self {
        let n = history.len();
        let mut author: Vec<Option<Arc<str>>> = vec![None; n];
        let mut subject: Vec<Option<Arc<str>>> = vec![None; n];
        if let Some((old, texts)) = seed {
            for (i, id) in history.ids.iter().enumerate() {
                if let Some(j) = old.position(id) {
                    author[i] = Some(texts.author[j as usize].clone());
                    subject[i] = Some(texts.subject[j as usize].clone());
                }
            }
        }
        let missing: Vec<(usize, gix::ObjectId)> =
            (0..n).filter(|&i| author[i].is_none()).map(|i| (i, history.ids[i])).collect();
        let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).min(8);
        let chunk = missing.len().div_ceil(threads).max(1);
        type Part = Vec<(usize, Arc<str>, Arc<str>)>;
        let mut parts: Vec<Part> = Vec::new();
        std::thread::scope(|scope| {
            let handles: Vec<_> = missing
                .chunks(chunk)
                .map(|ids| {
                    scope.spawn(move || {
                        let repo = repo.to_thread_local();
                        ids.iter()
                            .map(|&(i, id)| {
                                // Unreadable commits get empty text — the whole index isn't thrown away.
                                let (subject, author) = ctxcairn_read::commit::summary(&repo, id).unwrap_or_default();
                                (i, Arc::from(fold(&author)), Arc::from(fold(&subject)))
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            parts = handles.into_iter().map(|h| h.join().unwrap_or_default()).collect();
        });
        for (i, a, s) in parts.into_iter().flatten() {
            author[i] = Some(a);
            subject[i] = Some(s);
        }
        // If a thread died some entries are missing. Use empty text so indices don't drift.
        let empty: Arc<str> = Arc::from("");
        let fill = |v: Vec<Option<Arc<str>>>| v.into_iter().map(|t| t.unwrap_or_else(|| empty.clone())).collect();
        Self { author: fill(author), subject: fill(subject) }
    }

    /// Commit `i`'s subject, folded.
    pub fn subject(&self, i: usize) -> &str {
        &self.subject[i]
    }

    /// Commit `i`'s author name, folded.
    pub fn author(&self, i: usize) -> &str {
        &self.author[i]
    }
}
