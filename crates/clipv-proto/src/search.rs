/// Scores how well lowercase `haystack` matches lowercase `token`:
/// - Exact prefix: `60`
/// - Exact substring: `45`
/// - Ordered subsequence (for `len >= 2`, tighter spans score higher): `26..=34`
/// - 1-edit Damerau-Levenshtein typo on any word (for `len >= 4`): `22`
pub fn fuzzy_token_score(haystack: &str, token: &str) -> Option<i32> {
    if token.is_empty() || haystack.is_empty() {
        return None;
    }
    if haystack.starts_with(token) {
        return Some(60);
    }
    if haystack.contains(token) {
        return Some(45);
    }

    let tok_len = token.chars().count();
    if tok_len >= 2 && haystack.len() <= 512 {
        if let Some(span) = subsequence_span(haystack, token) {
            let extra = span.saturating_sub(tok_len);
            let bonus = (8usize.saturating_sub(extra / 2)) as i32;
            return Some(26 + bonus);
        }
    }

    if tok_len >= 4 {
        for word in haystack.split(|c: char| !c.is_alphanumeric()) {
            let w_len = word.chars().count();
            if w_len >= 3 && w_len.abs_diff(tok_len) <= 1 && damerau_levenshtein_le1(word, token) {
                return Some(22);
            }
        }
    }

    None
}

fn subsequence_span(haystack: &str, token: &str) -> Option<usize> {
    let mut t_iter = token.chars();
    let mut target = t_iter.next()?;
    let mut first_idx = None;
    for (idx, ch) in haystack.chars().enumerate() {
        if ch == target {
            if first_idx.is_none() {
                first_idx = Some(idx);
            }
            if let Some(next_t) = t_iter.next() {
                target = next_t;
            } else {
                return Some(idx - first_idx.unwrap_or(idx) + 1);
            }
        }
    }
    None
}

/// Returns `true` if `a` and `b` are within Damerau-Levenshtein distance <= 1
/// (0/1 substitution, insertion, deletion, or adjacent transposition).
pub fn damerau_levenshtein_le1(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let a_chars: Vec<char> = a.chars().take(65).collect();
    let b_chars: Vec<char> = b.chars().take(65).collect();
    if a_chars.len() > 64 || b_chars.len() > 64 {
        return false;
    }
    let (short, long) = if a_chars.len() <= b_chars.len() {
        (&a_chars[..], &b_chars[..])
    } else {
        (&b_chars[..], &a_chars[..])
    };
    let diff = long.len() - short.len();
    if diff > 1 {
        return false;
    }

    if diff == 0 {
        let mut mismatches = [0usize; 2];
        let mut count = 0usize;
        for (idx, (&x, &y)) in short.iter().zip(long.iter()).enumerate() {
            if x != y {
                if count == 2 {
                    return false;
                }
                mismatches[count] = idx;
                count += 1;
            }
        }
        return match count {
            0 | 1 => true,
            2 => {
                let (i, j) = (mismatches[0], mismatches[1]);
                j == i + 1 && short[i] == long[j] && short[j] == long[i]
            }
            _ => false,
        };
    }

    // Insertion / deletion of exactly 1 char
    let (mut i, mut j) = (0usize, 0usize);
    let mut skipped = false;
    while i < short.len() && j < long.len() {
        if short[i] == long[j] {
            i += 1;
            j += 1;
        } else if !skipped {
            skipped = true;
            j += 1;
        } else {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{damerau_levenshtein_le1, fuzzy_token_score};

    #[test]
    fn scores_prefix_substring_subsequence_and_typos() {
        assert_eq!(fuzzy_token_score("clipv daemon", "clip"), Some(60));
        assert_eq!(fuzzy_token_score("github.com/copyous", "copy"), Some(45));
        // Subsequence ("ghcp" -> "github.com/copyous")
        let sub = fuzzy_token_score("github.com/copyous", "ghcp").unwrap();
        assert!((26..=34).contains(&sub));
        // Transposition typo ("clpiv" -> "clipv")
        assert_eq!(fuzzy_token_score("local clipv repo", "clpiv"), Some(22));
        // Transposition typo ("rokcet" -> "rocket")
        assert_eq!(fuzzy_token_score("launch rocket", "rokcet"), Some(22));
        // Missing char typo ("relese" -> "release") matches via tight subsequence/edit
        assert!(fuzzy_token_score("prepare release notes", "relese").is_some());
        // Extra char typo ("rokcett" -> no, 2 edits; "rokket" vs "rocket" -> 1 edit)
        assert!(damerau_levenshtein_le1("rokket", "rocket"));
        assert!(!damerau_levenshtein_le1("rocket", "rocketszz"));
        // Non-match
        assert_eq!(fuzzy_token_score("alpha beta", "omega"), None);
    }
}
