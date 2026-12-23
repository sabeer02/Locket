use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::model::{MediaItem, SearchScope};

/// Ultra-fast fuzzy filter over filenames and/or personal captions.
/// Preserves the caller's existing sort order for equal scores, or ranks by fuzzy score when querying.
pub fn fuzzy_filter_indices(items: &[MediaItem], query: &str, scope: SearchScope) -> Vec<usize> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return (0..items.len()).collect();
    }

    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::new(
        trimmed,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, usize)> = Vec::new();

    for (idx, item) in items.iter().enumerate() {
        let name_score = if matches!(scope, SearchScope::All | SearchScope::Name) {
            buf.clear();
            let hay = Utf32Str::new(&item.file_name, &mut buf);
            pattern.score(hay, &mut matcher)
        } else {
            None
        };

        let caption_score = if matches!(scope, SearchScope::All | SearchScope::Caption)
            && !item.caption.is_empty()
        {
            buf.clear();
            let hay = Utf32Str::new(&item.caption, &mut buf);
            pattern.score(hay, &mut matcher)
        } else {
            None
        };

        let best = match (name_score, caption_score) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };

        if let Some(score) = best {
            scored.push((score, idx));
        }
    }

    // Sort highest fuzzy score first, keeping original sort order as tie-breaker.
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, idx)| idx).collect()
}
