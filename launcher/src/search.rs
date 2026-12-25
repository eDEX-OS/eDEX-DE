//! Fuzzy search over name, generic name, keywords and comment with recency boost.

use fuzzy_matcher::{skim::SkimMatcherV2, FuzzyMatcher};

use crate::{desktop::AppEntry, history::LaunchHistory};

pub struct AppSearch {
    matcher: SkimMatcherV2,
}

impl Default for AppSearch {
    fn default() -> Self {
        Self::new()
    }
}

impl AppSearch {
    pub fn new() -> Self {
        Self {
            matcher: SkimMatcherV2::default().ignore_case(),
        }
    }

    /// Rank apps for a query; an empty query lists recently used apps first.
    pub fn search<'a>(
        &self,
        query: &str,
        apps: &'a [AppEntry],
        history: &LaunchHistory,
        limit: usize,
    ) -> Vec<&'a AppEntry> {
        self.search_scored(query, apps, history, limit)
            .into_iter()
            .map(|(_, a)| a)
            .collect()
    }

    /// Like [`search`](Self::search) with the match score (higher is better; roughly 0..300 for
    /// typed queries, 0 for the empty-query listing).
    pub fn search_scored<'a>(
        &self,
        query: &str,
        apps: &'a [AppEntry],
        history: &LaunchHistory,
        limit: usize,
    ) -> Vec<(f64, &'a AppEntry)> {
        let query = query.trim();
        if query.is_empty() {
            // All recent ids, not just `limit`: uninstalled apps must not push still-installed
            // recent ones out of the list.
            let recent = history.recent(usize::MAX);
            let mut out: Vec<&AppEntry> = recent
                .iter()
                .filter_map(|id| apps.iter().find(|a| &a.id == id))
                .take(limit)
                .collect();
            for app in apps {
                if out.len() >= limit {
                    break;
                }
                if !out.iter().any(|a| a.id == app.id) {
                    out.push(app);
                }
            }
            return out.into_iter().map(|a| (0.0, a)).collect();
        }
        let mut scored: Vec<(f64, &AppEntry)> = apps
            .iter()
            .filter_map(|app| {
                let name = self
                    .matcher
                    .fuzzy_match(&app.name, query)
                    .map(|s| s as f64 * 1.0);
                let generic = app
                    .generic_name
                    .as_deref()
                    .and_then(|g| self.matcher.fuzzy_match(g, query))
                    .map(|s| s as f64 * 0.8);
                let keywords = app
                    .keywords
                    .iter()
                    .filter_map(|k| self.matcher.fuzzy_match(k, query))
                    .max()
                    .map(|s| s as f64 * 0.7);
                let comment = app
                    .comment
                    .as_deref()
                    .and_then(|c| self.matcher.fuzzy_match(c, query))
                    .map(|s| s as f64 * 0.4);
                let exec = self
                    .matcher
                    .fuzzy_match(&app.exec, query)
                    .map(|s| s as f64 * 0.3);
                let best = [name, generic, keywords, comment, exec]
                    .into_iter()
                    .flatten()
                    .fold(None, |acc: Option<f64>, s| {
                        Some(acc.map_or(s, |a| a.max(s)))
                    })?;
                let prefix_bonus = if app.name.to_lowercase().starts_with(&query.to_lowercase()) {
                    40.0
                } else {
                    0.0
                };
                Some((
                    best + prefix_bonus + history.boost(&app.id) as f64 * 30.0,
                    app,
                ))
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.name.cmp(&b.1.name))
        });
        scored.truncate(limit);
        scored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn app(id: &str, name: &str, kw: &[&str]) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: name.into(),
            generic_name: None,
            exec: name.to_lowercase(),
            icon: None,
            categories: vec![],
            keywords: kw.iter().map(|s| s.to_string()).collect(),
            comment: None,
            terminal: false,
            path: None,
            startup_wm_class: None,
            file: PathBuf::from("/dev/null"),
        }
    }

    #[test]
    fn ranks_prefix_and_keywords() {
        let apps = vec![
            app("ff", "Firefox", &["browser", "web"]),
            app("files", "Files", &[]),
            app("kitty", "kitty", &["terminal"]),
        ];
        let search = AppSearch::new();
        let history = LaunchHistory::default();
        let r = search.search("fire", &apps, &history, 8);
        assert_eq!(r[0].name, "Firefox");
        let r = search.search("browser", &apps, &history, 8);
        assert_eq!(r[0].name, "Firefox");
        let r = search.search("term", &apps, &history, 8);
        assert_eq!(r[0].name, "kitty");
        assert!(search.search("zzzz", &apps, &history, 8).is_empty());
    }

    #[test]
    fn empty_query_skips_uninstalled_recent_apps() {
        let apps = vec![
            app("a", "Alpha", &[]),
            app("b", "Beta", &[]),
            app("z", "Zeta", &[]),
        ];
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("h.json"),
            r#"{"counts":{},"last":{"gone1":30,"gone2":20,"z":10}}"#,
        )
        .unwrap();
        let history = LaunchHistory::load(dir.path().join("h.json"));
        let r = AppSearch::new().search("", &apps, &history, 2);
        assert_eq!(r[0].id, "z");
    }
}
