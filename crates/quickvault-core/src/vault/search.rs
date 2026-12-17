//! Fuzzy search index over item summaries.
//!
//! Matching: `nucleo-matcher` 0.3 (subsequence fuzzy match) on pre-folded haystacks, plus a
//! small typo fallback (Damerau-Levenshtein, optimal string alignment) on name and host words
//! because nucleo itself tolerates no transpositions.
//!
//! Folding (done once at build time for items, once per query for the query): Unicode NFD
//! decomposition, drop combining marks (so `ş`→`s`, `ğ`→`g`, `ç`→`c`, `ö`→`o`, `ü`→`u`,
//! and `İ` = `I` + U+0307 → `i`), lowercase, and the dotless `ı` → `i`.
//!
//! Ranking, per item, for a non-empty query:
//! ```text
//! match   = max(name_score, subtitle_score * 1/2, host_score * 3/4)   // nucleo; typo fallback
//! typo    = 26 * len + 10 - 30 * edits (host words * 3/4), for a word with no fuzzy match
//!           + 100 if the folded name equals the query, +40 if it starts with it
//! context = +100 if the item matches the context
//! usage   = 4 * floor(log2(count + 1))          (frequency, at most about 40)
//!           + 30 / 20 / 10 if last used < 1 day / 7 days / 30 days ago (recency)
//! score   = match + context + usage
//! ```
//! A multi-word query is split on whitespace: every word must match some field (name,
//! subtitle or a host) and `match` is the sum of the best field score per word; the exact and
//! prefix name bonuses compare the whole query. Typo tolerance applies per word.
//! Ties break on folded name, then id, so the order is deterministic.
//! An empty query lists: context matches, then favorites, then used items (most recent first),
//! then everything else by name. Within the first two groups, usage orders the items.
//!
//!
//! Context matching of `Domain` URIs (the default) uses a domain map built at index time, so
//! a lookup costs one hash probe. Other match types and the app-name fallback run per
//! candidate through `uri_matches` or a word map.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::{Deserialize, Serialize};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;
use url::Url;
use uuid::Uuid;

use zeroize::Zeroize;

use super::decrypt::{ItemId, ItemSummary};
use super::model::UriMatchType;
use super::uri_match::{base_domain, compile_uri_regex, uri_matches_compiled};

const CONTEXT_BONUS: u32 = 100;
const EXACT_NAME_BONUS: u32 = 100;
const PREFIX_NAME_BONUS: u32 = 40;
const MAX_TYPO_WORD: usize = 32;

struct QWord {
    pattern: Pattern,
    chars: Vec<char>,
}

fn typo_eligible(c: &[char]) -> bool {
    (4..=MAX_TYPO_WORD).contains(&c.len())
}

/// 64-bit set of the characters in a word (hashed), for a cheap edit-distance prefilter.
fn char_mask(c: impl Iterator<Item = char>) -> u64 {
    c.fold(0, |m, c| m | 1u64 << (c as u32 % 64))
}

/// Where the user is: a page URL, or an app.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub url: Option<Url>,
    pub app_bundle_id: Option<String>,
    pub app_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub id: ItemId,
    pub score: u32,
    pub context_match: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub count: u32,
    pub last_used_unix: u64,
}

/// Usage counters per item. Serialized as a list of entries (JSON object keys must be strings).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageStats {
    #[serde(with = "entries")]
    map: HashMap<ItemId, Usage>,
}

mod entries {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(m: &HashMap<ItemId, Usage>, s: S) -> Result<S::Ok, S::Error> {
        let mut v: Vec<(&ItemId, &Usage)> = m.iter().collect();
        v.sort_by_key(|(id, _)| (id.account, id.cipher));
        serde::Serialize::serialize(&v, s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<HashMap<ItemId, Usage>, D::Error> {
        let v: Vec<(ItemId, Usage)> = Deserialize::deserialize(d)?;
        Ok(v.into_iter().collect())
    }
}

impl UsageStats {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, id: ItemId, now: u64) {
        let u = self.map.entry(id).or_insert(Usage {
            count: 0,
            last_used_unix: 0,
        });
        u.count = u.count.saturating_add(1);
        u.last_used_unix = u.last_used_unix.max(now);
    }

    pub fn get(&self, id: ItemId) -> Option<Usage> {
        self.map.get(&id).copied()
    }

    /// Adds the counters of `other` to these. `ItemId` carries the account, so merging the
    /// stats of several accounts never mixes the counters of different items.
    pub fn merge(&mut self, other: &UsageStats) {
        for (id, u) in &other.map {
            let e = self.map.entry(*id).or_insert(Usage {
                count: 0,
                last_used_unix: 0,
            });
            e.count = e.count.saturating_add(u.count);
            e.last_used_unix = e.last_used_unix.max(u.last_used_unix);
        }
    }

    fn bonus(&self, id: ItemId, now: u64) -> u32 {
        let Some(u) = self.map.get(&id) else { return 0 };
        let freq = 4 * (32 - (u.count.saturating_add(1)).leading_zeros() - 1);
        let age = now.saturating_sub(u.last_used_unix);
        let recency = if age < 86_400 {
            30
        } else if age < 7 * 86_400 {
            20
        } else if age < 30 * 86_400 {
            10
        } else {
            0
        };
        freq + recency
    }
}

/// Lowercase, accent-stripped, Turkish-aware form used for all matching.
pub fn fold(s: &str) -> String {
    s.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ı' { 'i' } else { c })
        .collect()
}

struct Entry {
    summary: ItemSummary,
    name: String,
    subtitle: Option<String>,
    hosts: Vec<String>,
    /// Folded words of the name (for app-name context and typo matching).
    name_words: Vec<String>,
    /// Folded host labels (`www`, `github`, `com`), for typo matching.
    host_words: Vec<String>,
    name_masks: Vec<u64>,
    host_masks: Vec<u64>,
    /// Parallel to `summary.uris`: the compiled pattern of a `RegularExpression` URI (`None`
    /// for other match types and invalid patterns). Compiled once when the entry is made, and
    /// dropped with the entry (at lock or when the account leaves the index).
    uri_regexes: Vec<Option<regex::Regex>>,
}

/// Wipes every decrypted string of the entry when it is dropped: the summary and the
/// folded copies made from it.
impl Drop for Entry {
    fn drop(&mut self) {
        self.summary.zeroize();
        self.name.zeroize();
        self.subtitle.zeroize();
        self.hosts.zeroize();
        self.name_words.zeroize();
        self.host_words.zeroize();
        #[cfg(test)]
        WIPED.with(|c| c.set(c.get() + 1));
    }
}

#[cfg(test)]
thread_local! {
    /// Entries wiped on this thread (test hook).
    static WIPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
pub struct SearchIndex {
    entries: Vec<Entry>,
    by_id: HashMap<ItemId, usize>,
    /// Base domain of web URIs with the Domain match type -> entry indexes.
    domain_map: HashMap<String, Vec<u32>>,
    /// (entry, position in `summary.uris`) of URIs with another match type (checked with
    /// `uri_matches_compiled` and the entry's compiled regex).
    complex_uris: Vec<(u32, u32)>,
    /// First word of a name -> entry indexes (app-name context).
    name_word_map: HashMap<String, Vec<u32>>,
    /// Folded bundle id taken from an app URI (`macapp://com.example.mail`) -> entry indexes.
    bundle_map: HashMap<String, Vec<u32>>,
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_item_uri(uri: &str) -> Option<Url> {
    let uri = uri.trim();
    if uri.is_empty() {
        return None;
    }
    if uri.contains("://") {
        Url::parse(uri).ok()
    } else {
        Url::parse(&format!("https://{uri}")).ok()
    }
}

/// The bundle id an app URI stands for: a leading `macapp://` or `iosapp://` removed,
/// trimmed, folded. A URI with any other scheme (a web URL) gives an empty key.
fn bundle_key(uri: &str) -> String {
    let uri = uri.trim();
    let lower = uri.to_ascii_lowercase();
    let rest = match ["macapp://", "iosapp://"]
        .iter()
        .find(|p| lower.starts_with(**p))
    {
        Some(p) => &uri[p.len()..],
        None if uri.contains("://") => return String::new(),
        None => uri,
    };
    fold(rest.trim())
}

impl Drop for SearchIndex {
    fn drop(&mut self) {
        self.wipe_maps();
    }
}

impl SearchIndex {
    pub fn build(items: Vec<ItemSummary>) -> SearchIndex {
        let mut idx = SearchIndex::default();
        idx.entries = items.into_iter().map(make_entry).collect();
        idx.reindex();
        idx
    }

    /// Wipes the keys of the maps (they are folded copies of decrypted text) and empties them.
    fn wipe_maps(&mut self) {
        for (mut k, _) in self.domain_map.drain() {
            k.zeroize();
        }
        for (mut k, _) in self.name_word_map.drain() {
            k.zeroize();
        }
        for (mut k, _) in self.bundle_map.drain() {
            k.zeroize();
        }
        self.complex_uris.clear();
        self.by_id.clear();
    }

    fn reindex(&mut self) {
        self.wipe_maps();
        for (i, e) in self.entries.iter().enumerate() {
            let i = i as u32;
            self.by_id.insert(e.summary.id, i as usize);
            if let Some(w) = e.name_words.first() {
                self.name_word_map.entry(w.clone()).or_default().push(i);
            }
            for (u, su) in e.summary.uris.iter().enumerate() {
                let uri = &su.uri;
                let never = su.match_type == Some(UriMatchType::Never);
                // A `Never` URI matches nothing, also not by bundle id.
                let bundle = if never {
                    String::new()
                } else {
                    bundle_key(uri)
                };
                if !bundle.is_empty() {
                    let v = self.bundle_map.entry(bundle).or_default();
                    if v.last() != Some(&i) {
                        v.push(i);
                    }
                }
                match su.match_type.unwrap_or(UriMatchType::Domain) {
                    UriMatchType::Never => {}
                    UriMatchType::Domain => {
                        let Some(url) = parse_item_uri(uri) else {
                            continue;
                        };
                        if !matches!(url.scheme(), "http" | "https") {
                            continue;
                        }
                        if let Some(d) = url.host_str().and_then(base_domain) {
                            let v = self.domain_map.entry(d).or_default();
                            if v.last() != Some(&i) {
                                v.push(i);
                            }
                        }
                    }
                    _ => self.complex_uris.push((i, u as u32)),
                }
            }
        }
    }

    pub fn replace_account(&mut self, account: Uuid, items: impl IntoIterator<Item = ItemSummary>) {
        self.entries.retain(|e| e.summary.id.account != account);
        self.entries.extend(items.into_iter().map(make_entry));
        self.reindex();
    }

    pub fn remove_account(&mut self, account: Uuid) {
        self.entries.retain(|e| e.summary.id.account != account);
        self.reindex();
    }

    pub fn get(&self, id: ItemId) -> Option<&ItemSummary> {
        self.by_id.get(&id).map(|&i| &self.entries[i].summary)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Compiled `RegularExpression` URI patterns held by the index.
    #[cfg(test)]
    fn compiled_regexes(&self) -> usize {
        self.entries
            .iter()
            .flat_map(|e| &e.uri_regexes)
            .filter(|r| r.is_some())
            .count()
    }

    /// Indexes of the items that match the context.
    fn context_set(&self, ctx: Option<&Context>) -> HashSet<u32> {
        let mut out = HashSet::new();
        let Some(ctx) = ctx else { return out };
        if let Some(page) = &ctx.url {
            let userinfo = !page.username().is_empty() || page.password().is_some();
            if !userinfo && matches!(page.scheme(), "http" | "https") {
                if let Some(d) = page.host_str().and_then(base_domain) {
                    if let Some(v) = self.domain_map.get(&d) {
                        out.extend(v.iter().copied());
                    }
                }
            }
            for &(i, u) in &self.complex_uris {
                if out.contains(&i) {
                    continue;
                }
                let e = &self.entries[i as usize];
                let su = &e.summary.uris[u as usize];
                let re = e.uri_regexes.get(u as usize).and_then(Option::as_ref);
                if uri_matches_compiled(&su.uri, su.match_type, UriMatchType::Domain, page, re) {
                    out.insert(i);
                }
            }
        } else {
            if let Some(bundle) = ctx.app_bundle_id.as_deref() {
                let bundle = fold(bundle.trim());
                if let Some(v) = self.bundle_map.get(&bundle).filter(|_| !bundle.is_empty()) {
                    out.extend(v.iter().copied());
                }
            }
            if let Some(app) = ctx.app_name.as_deref() {
                self.app_name_matches(app, &mut out);
            }
        }
        out
    }

    fn app_name_matches(&self, app: &str, out: &mut HashSet<u32>) {
        let app = fold(app);
        {
            let app = app.trim();
            if let Some(first) = words(app).first() {
                if let Some(cands) = self.name_word_map.get(first) {
                    for &i in cands {
                        if contains_words(&self.entries[i as usize].name_words, &words(app)) {
                            out.insert(i);
                        }
                    }
                }
                // Names whose first word differs but contain the app name later on.
                if words(app).len() == 1 {
                    for (i, e) in self.entries.iter().enumerate() {
                        if e.name_words.iter().skip(1).any(|w| w == first) {
                            out.insert(i as u32);
                        }
                    }
                }
            }
        }
    }

    pub fn search(
        &self,
        query: &str,
        ctx: Option<&Context>,
        usage: &UsageStats,
        now: u64,
        limit: usize,
    ) -> Vec<SearchHit> {
        if limit == 0 {
            return Vec::new();
        }
        let in_ctx = self.context_set(ctx);
        let q = fold(query);
        let q = q.trim();
        if q.is_empty() {
            return self.browse(&in_ctx, usage, now, limit);
        }

        let qwords: Vec<QWord> = q
            .split_whitespace()
            .map(|w| QWord {
                pattern: Pattern::new(
                    w,
                    CaseMatching::Ignore,
                    Normalization::Never,
                    AtomKind::Fuzzy,
                ),
                chars: w.chars().collect(),
            })
            .collect();
        // Longer words are more selective, so a failing item exits sooner.
        let mut qwords = qwords;
        qwords.sort_by_key(|w| Reverse(w.chars.len()));
        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut buf = Vec::new();
        // Typo tolerance (per word) runs for every item, not only when the fuzzy hits do not
        // fill the list: in a big vault weak fuzzy hits would otherwise hide the item the
        // user meant. It runs only for a word with no fuzzy match in the item, behind a
        // char-mask prefilter, so one pass covers both.
        let typo = qwords.iter().any(|w| typo_eligible(&w.chars));
        let mut hits: Vec<(u32, usize)> = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            if let Some(s) = self.match_score(e, q, &qwords, typo, &mut matcher, &mut buf) {
                hits.push((s, i));
            }
        }

        let mut scored: Vec<(u32, usize, bool)> = hits
            .into_iter()
            .map(|(m, i)| {
                let e = &self.entries[i];
                let c = in_ctx.contains(&(i as u32));
                let s = m + if c { CONTEXT_BONUS } else { 0 } + usage.bonus(e.summary.id, now);
                (s, i, c)
            })
            .collect();
        let cmp = |a: &(u32, usize, bool), b: &(u32, usize, bool)| {
            b.0.cmp(&a.0)
                .then_with(|| self.entries[a.1].name.cmp(&self.entries[b.1].name))
                .then_with(|| {
                    id_key(self.entries[a.1].summary.id).cmp(&id_key(self.entries[b.1].summary.id))
                })
        };
        top_n(&mut scored, limit, cmp);
        scored
            .into_iter()
            .map(|(score, i, context_match)| SearchHit {
                id: self.entries[i].summary.id,
                score,
                context_match,
            })
            .collect()
    }

    /// Every query word must match some field; the score is the sum of the best field
    /// score per word. With `typo`, a word with no fuzzy match may match by edit distance.
    fn match_score(
        &self,
        e: &Entry,
        q: &str,
        qwords: &[QWord],
        typo: bool,
        matcher: &mut Matcher,
        buf: &mut Vec<char>,
    ) -> Option<u32> {
        let mut total = 0u32;
        for w in qwords {
            let mut best: Option<u32> = None;
            let mut take = |s: Option<u32>, num: u32, den: u32| {
                if let Some(s) = s {
                    let s = s * num / den;
                    best = Some(best.map_or(s, |b| b.max(s)));
                }
            };
            take(w.pattern.score(Utf32Str::new(&e.name, buf), matcher), 1, 1);
            if let Some(sub) = &e.subtitle {
                take(w.pattern.score(Utf32Str::new(sub, buf), matcher), 1, 2);
            }
            for h in &e.hosts {
                take(w.pattern.score(Utf32Str::new(h, buf), matcher), 3, 4);
            }
            if best.is_none() && typo && typo_eligible(&w.chars) {
                best = typo_score(e, &w.chars);
            }
            total += best?;
        }
        if e.name == q {
            total += EXACT_NAME_BONUS;
        } else if e.name.starts_with(q) {
            total += PREFIX_NAME_BONUS;
        }
        Some(total)
    }

    fn browse(
        &self,
        in_ctx: &HashSet<u32>,
        usage: &UsageStats,
        now: u64,
        limit: usize,
    ) -> Vec<SearchHit> {
        // (tier, usage bonus or recency, entry)
        let mut v: Vec<(u8, u64, usize)> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let id = e.summary.id;
                let u = usage.get(id);
                if in_ctx.contains(&(i as u32)) {
                    (0, u64::from(usage.bonus(id, now)), i)
                } else if e.summary.favorite {
                    (1, u64::from(usage.bonus(id, now)), i)
                } else if let Some(u) = u {
                    (2, u.last_used_unix, i)
                } else {
                    (3, 0, i)
                }
            })
            .collect();
        let cmp = |a: &(u8, u64, usize), b: &(u8, u64, usize)| {
            a.0.cmp(&b.0)
                .then(Reverse(a.1).cmp(&Reverse(b.1)))
                .then_with(|| self.entries[a.2].name.cmp(&self.entries[b.2].name))
                .then_with(|| {
                    id_key(self.entries[a.2].summary.id).cmp(&id_key(self.entries[b.2].summary.id))
                })
        };
        top_n(&mut v, limit, cmp);
        v.into_iter()
            .map(|(tier, _, i)| SearchHit {
                id: self.entries[i].summary.id,
                score: match tier {
                    0 => 3000,
                    1 => 2000,
                    2 => 1000,
                    _ => 0,
                },
                context_match: tier == 0,
            })
            .collect()
    }
}

fn id_key(id: ItemId) -> (Uuid, Uuid) {
    (id.account, id.cipher)
}

/// Keeps the best `n` of `v` (by `cmp`), sorted.
fn top_n<T>(v: &mut Vec<T>, n: usize, cmp: impl Fn(&T, &T) -> std::cmp::Ordering) {
    if v.len() > n {
        v.select_nth_unstable_by(n - 1, &cmp);
        v.truncate(n);
    }
    v.sort_by(cmp);
}

fn contains_words(haystack: &[String], needle: &[String]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn make_entry(summary: ItemSummary) -> Entry {
    let name = fold(&summary.name);
    let subtitle = summary
        .subtitle
        .as_deref()
        .map(fold)
        .filter(|s| !s.is_empty());
    let mut hosts = Vec::new();
    let mut host_words = Vec::new();
    for u in &summary.uris {
        if let Some(h) = parse_item_uri(&u.uri).and_then(|u| u.host_str().map(fold)) {
            host_words.extend(h.split('.').filter(|l| !l.is_empty()).map(str::to_owned));
            hosts.push(h);
        }
    }
    let name_words = words(&name);
    let uri_regexes = summary
        .uris
        .iter()
        .map(|u| match u.match_type {
            Some(UriMatchType::RegularExpression) => compile_uri_regex(&u.uri),
            _ => None,
        })
        .collect();
    Entry {
        uri_regexes,
        summary,
        name,
        subtitle,
        hosts,
        name_masks: name_words.iter().map(|w| char_mask(w.chars())).collect(),
        host_masks: host_words.iter().map(|w| char_mask(w.chars())).collect(),
        name_words,
        host_words,
    }
}

/// Typo-tolerant score against whole words of the name and host labels.
fn typo_score(e: &Entry, q: &[char]) -> Option<u32> {
    let mut best: Option<u32> = None;
    let max_dist = if q.len() >= 8 { 2 } else { 1 };
    let qmask = char_mask(q.iter().copied());
    let mut try_word = |w: &str, mask: u64, num: u32, den: u32| {
        // Each edit removes at most one distinct query character from the word.
        if (qmask & !mask).count_ones() as usize > max_dist {
            return;
        }
        let wlen = w.chars().count();
        if wlen.abs_diff(q.len()) > max_dist || wlen > MAX_TYPO_WORD {
            return;
        }
        let wc: Vec<char> = w.chars().collect();
        let d = osa_distance(q, &wc);
        if d >= 1 && d <= max_dist {
            // About what nucleo gives a whole-word match of this length (26 * len + 10),
            // less 30 per edit: a near-whole-word typo beats a scattered subsequence.
            let n = q.len() as u32;
            let s = (26 * n + 10).saturating_sub(30 * d as u32) * num / den;
            best = Some(best.map_or(s, |b| b.max(s)));
        }
    };
    for (w, m) in e.name_words.iter().zip(&e.name_masks) {
        try_word(w, *m, 1, 1);
    }
    for (w, m) in e.host_words.iter().zip(&e.host_masks) {
        try_word(w, *m, 3, 4);
    }
    best
}

/// Optimal string alignment distance (adjacent transposition counts as one edit).
fn osa_distance(a: &[char], b: &[char]) -> usize {
    let (n, m) = (a.len(), b.len());
    let w = m + 1;
    let mut d = [0u8; (MAX_TYPO_WORD + 1) * (MAX_TYPO_WORD + 1)];
    for i in 0..=n {
        d[i * w] = i as u8;
    }
    for (j, cell) in d.iter_mut().enumerate().take(m + 1) {
        *cell = j as u8;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = u8::from(a[i - 1] != b[j - 1]);
            let mut v = (d[(i - 1) * w + j] + 1)
                .min(d[i * w + j - 1] + 1)
                .min(d[(i - 1) * w + j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[(i - 2) * w + j - 2] + 1);
            }
            d[i * w + j] = v;
        }
    }
    d[n * w + m] as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::decrypt::{SummaryKind, SummaryUri};
    use std::time::Instant;

    const ACC: Uuid = Uuid::from_u128(1);

    fn item_in(account: Uuid, n: u128, name: &str, uris: &[&str]) -> ItemSummary {
        ItemSummary {
            id: ItemId {
                account,
                cipher: Uuid::from_u128(n),
            },
            org_id: None,
            kind: SummaryKind::Login,
            name: name.to_owned(),
            subtitle: None,
            uris: uris
                .iter()
                .enumerate()
                .map(|(index, s)| SummaryUri {
                    index,
                    uri: (*s).to_owned(),
                    match_type: None,
                })
                .collect(),
            favorite: false,
            reprompt: false,
            view_password: true,
            has_totp: false,
            has_password: true,
            field_names: vec![],
            has_notes: false,
            card_fields: vec![],
            identity_fields: vec![],
            has_ssh_private_key: false,
        }
    }

    fn item(n: u128, name: &str, uris: &[&str]) -> ItemSummary {
        item_in(ACC, n, name, uris)
    }

    fn id(n: u128) -> ItemId {
        ItemId {
            account: ACC,
            cipher: Uuid::from_u128(n),
        }
    }

    fn ctx_url(u: &str) -> Context {
        Context {
            url: Some(Url::parse(u).unwrap()),
            ..Default::default()
        }
    }

    fn ids(h: &[SearchHit]) -> Vec<ItemId> {
        h.iter().map(|h| h.id).collect()
    }

    #[test]
    fn exact_name_beats_fuzzy() {
        let ix = SearchIndex::build(vec![
            item(1, "Gitlab Hub Notes", &[]),
            item(2, "GitHub", &[]),
            item(3, "Gardening Idea Tracker Hub", &[]),
        ]);
        let h = ix.search("github", None, &UsageStats::new(), 0, 10);
        assert_eq!(h[0].id, id(2));
    }

    #[test]
    fn typo_still_matches() {
        let ix = SearchIndex::build(vec![item(1, "GitHub", &[]), item(2, "Amazon", &[])]);
        let h = ix.search("gihtub", None, &UsageStats::new(), 0, 10);
        assert_eq!(ids(&h), vec![id(1)]);
    }

    #[test]
    fn typo_match_is_not_crowded_out_by_fuzzy_noise() {
        // Every noise name holds g-i-h-t-u-b as a subsequence, so it is a fuzzy hit.
        let mut items: Vec<ItemSummary> = (0..200)
            .map(|n| item(n + 10, &format!("Gift Hut Club {n}"), &[]))
            .collect();
        items.push(item(1, "GitHub", &[]));
        let ix = SearchIndex::build(items);
        let h = ix.search("gihtub", None, &UsageStats::new(), 0, 10);
        assert_eq!(h.len(), 10);
        assert!(ids(&h).contains(&id(1)), "{h:?}");
    }

    #[test]
    fn context_url_items_first_on_empty_query() {
        let mut fav = item(1, "Aaa Favorite", &["https://other.com"]);
        fav.favorite = true;
        let ix = SearchIndex::build(vec![
            fav,
            item(2, "Zeta", &["https://www.github.com/login"]),
            item(3, "Beta", &[]),
        ]);
        let c = ctx_url("https://gist.github.com/x");
        let h = ix.search("", Some(&c), &UsageStats::new(), 0, 10);
        assert_eq!(h[0].id, id(2));
        assert!(h[0].context_match);
        assert!(!h[1].context_match);
    }

    #[test]
    fn context_bonus_on_query() {
        let ix = SearchIndex::build(vec![
            item(1, "Work Mail", &["https://mail.other.com"]),
            item(2, "Work Mail", &["https://mail.example.com"]),
        ]);
        let c = ctx_url("https://example.com/");
        let h = ix.search("work mail", Some(&c), &UsageStats::new(), 0, 10);
        assert_eq!(h[0].id, id(2));
        assert!(h[0].context_match && !h[1].context_match);
        let h = ix.search("work mail", None, &UsageStats::new(), 0, 10);
        assert!(!h[0].context_match);
    }

    #[test]
    fn recent_usage_breaks_ties() {
        let ix = SearchIndex::build(vec![item(1, "Server", &[]), item(2, "Server", &[])]);
        let mut u = UsageStats::new();
        u.record(id(2), 1_000_000);
        let h = ix.search("server", None, &u, 1_000_100, 10);
        assert_eq!(h[0].id, id(2));
        assert!(h[0].score > h[1].score);
    }

    #[test]
    fn favorites_after_context_on_empty_query() {
        let mut fav = item(1, "Aaa", &[]);
        fav.favorite = true;
        let ix = SearchIndex::build(vec![
            item(3, "Plain", &[]),
            fav,
            item(2, "Ctx", &["https://example.com"]),
            item(4, "Used", &[]),
        ]);
        let mut u = UsageStats::new();
        u.record(id(4), 50);
        let c = ctx_url("https://example.com/a");
        let h = ix.search("", Some(&c), &u, 100, 10);
        assert_eq!(ids(&h), vec![id(2), id(1), id(4), id(3)]);
    }

    #[test]
    fn app_name_context_when_no_url() {
        let ix = SearchIndex::build(vec![item(1, "Slack Work", &[]), item(2, "Other", &[])]);
        let c = Context {
            app_name: Some("Slack".into()),
            ..Default::default()
        };
        let h = ix.search("", Some(&c), &UsageStats::new(), 0, 10);
        assert_eq!(h[0].id, id(1));
        assert!(h[0].context_match && !h[1].context_match);
    }

    #[test]
    fn context_bundle_id_matches_app_uri() {
        let ix = SearchIndex::build(vec![
            item(1, "Mail A", &["macapp://com.example.mail"]),
            item(2, "Mail B", &["com.example.mail"]),
            item(3, "Mail C", &["https://mail.example.com"]),
            item(4, "Mail D", &["  IOSAPP://Com.Example.MAIL "]),
        ]);
        let c = Context {
            app_bundle_id: Some("COM.example.Mail".into()),
            ..Default::default()
        };
        let h = ix.search("", Some(&c), &UsageStats::new(), 0, 10);
        let matched: HashSet<ItemId> = h.iter().filter(|h| h.context_match).map(|h| h.id).collect();
        assert_eq!(matched, HashSet::from([id(1), id(2), id(4)]));
    }

    #[test]
    fn context_bundle_id_skips_never_uri() {
        let mut never = item(1, "Mail Never", &["macapp://com.example.mail"]);
        never.uris[0].match_type = Some(UriMatchType::Never);
        let mut mixed = item(
            2,
            "Mail Mixed",
            &["macapp://com.example.mail", "com.example.mail"],
        );
        mixed.uris[0].match_type = Some(UriMatchType::Never);
        let ix = SearchIndex::build(vec![
            never,
            mixed,
            item(3, "Mail Default", &["macapp://com.example.mail"]),
        ]);
        let c = Context {
            app_bundle_id: Some("com.example.mail".into()),
            ..Default::default()
        };
        let h = ix.search("", Some(&c), &UsageStats::new(), 0, 10);
        let matched: HashSet<ItemId> = h.iter().filter(|h| h.context_match).map(|h| h.id).collect();
        assert_eq!(matched, HashSet::from([id(2), id(3)]));
    }

    #[test]
    fn localhost_items_do_not_match_other_sites() {
        let ix = SearchIndex::build(vec![
            item(1, "Local app", &["http://localhost:3000"]),
            item(2, "Local bare", &["localhost:3000"]),
            item(3, "Local host", &["localhost"]),
            item(4, "Loopback", &["http://127.0.0.1:8080/login"]),
            item(5, "Facebook", &["https://www.facebook.com"]),
        ]);
        let c = Context {
            url: Some(Url::parse("https://www.facebook.com/login").unwrap()),
            app_bundle_id: Some("com.google.Chrome".into()),
            app_name: Some("Google Chrome".into()),
        };
        let h = ix.search("", Some(&c), &UsageStats::new(), 0, 10);
        let matched: Vec<ItemId> = h.iter().filter(|h| h.context_match).map(|h| h.id).collect();
        assert_eq!(matched, vec![id(5)]);
        let app = Context { url: None, ..c };
        let h = ix.search("", Some(&app), &UsageStats::new(), 0, 10);
        assert!(h.iter().all(|h| !h.context_match), "app context: {h:?}");
    }

    #[test]
    fn context_url_wins_over_app() {
        let ix = SearchIndex::build(vec![
            item(1, "App", &["macapp://com.example.mail"]),
            item(2, "Web", &["https://example.com"]),
        ]);
        let c = Context {
            url: Some(Url::parse("https://example.com/").unwrap()),
            app_bundle_id: Some("com.example.mail".into()),
            ..Default::default()
        };
        let h = ix.search("", Some(&c), &UsageStats::new(), 0, 10);
        let matched: Vec<ItemId> = h.iter().filter(|h| h.context_match).map(|h| h.id).collect();
        assert_eq!(matched, vec![id(2)]);
    }

    #[test]
    fn turkish_case_and_accents_match() {
        let ix = SearchIndex::build(vec![
            item(1, "İSTANBUL Kart", &[]),
            item(2, "Şifre Yöneticisi", &[]),
            item(3, "Irmak Işık", &[]),
        ]);
        let u = UsageStats::new();
        assert_eq!(ix.search("istanbul", None, &u, 0, 10)[0].id, id(1));
        assert_eq!(ix.search("sifre", None, &u, 0, 10)[0].id, id(2));
        assert_eq!(ix.search("yoneticisi", None, &u, 0, 10)[0].id, id(2));
        assert_eq!(ix.search("ıstanbul", None, &u, 0, 10)[0].id, id(1));
        assert_eq!(ix.search("isik", None, &u, 0, 10)[0].id, id(3));
        assert_eq!(fold("İI ıŞğÇöÜ"), "ii isgcou");
    }

    #[test]
    fn replace_account_keeps_other_accounts() {
        let other = Uuid::from_u128(2);
        let mut ix = SearchIndex::build(vec![item(1, "One", &[]), item_in(other, 2, "Two", &[])]);
        ix.replace_account(ACC, vec![item(3, "Three", &[])]);
        assert_eq!(ix.len(), 2);
        assert!(ix.get(id(1)).is_none());
        assert!(ix.get(id(3)).is_some());
        assert!(ix
            .get(ItemId {
                account: other,
                cipher: Uuid::from_u128(2)
            })
            .is_some());
        ix.remove_account(other);
        assert_eq!(ix.len(), 1);
    }

    #[test]
    fn multi_word_spans_name_and_username() {
        let mut a = item(1, "GitHub", &[]);
        a.subtitle = Some("ali".into());
        let mut b = item(2, "GitHub", &[]);
        b.subtitle = Some("veli".into());
        let ix = SearchIndex::build(vec![a, b, item(3, "Ali Notes", &[])]);
        let h = ix.search("github ali", None, &UsageStats::new(), 0, 10);
        assert_eq!(h[0].id, id(1));
    }

    #[test]
    fn multi_word_spans_name_and_host() {
        let ix = SearchIndex::build(vec![
            item(1, "Work", &["https://mail.example.com"]),
            item(2, "Work", &["https://files.example.com"]),
        ]);
        let h = ix.search("work mail", None, &UsageStats::new(), 0, 10);
        assert_eq!(ids(&h), vec![id(1)]);
    }

    #[test]
    fn multi_word_requires_all_words() {
        let ix = SearchIndex::build(vec![item(1, "GitHub", &[])]);
        assert!(ix
            .search("github zzz", None, &UsageStats::new(), 0, 10)
            .is_empty());
    }

    #[test]
    fn multi_word_typo_per_word() {
        let mut a = item(1, "GitHub", &[]);
        a.subtitle = Some("alice".into());
        let ix = SearchIndex::build(vec![a]);
        let h = ix.search("gihtub alice", None, &UsageStats::new(), 0, 10);
        assert_eq!(ids(&h), vec![id(1)]);
    }

    #[test]
    fn limit_is_respected() {
        let ix = SearchIndex::build(
            (0..20)
                .map(|n| item(n, &format!("Item {n}"), &[]))
                .collect(),
        );
        let u = UsageStats::new();
        assert_eq!(ix.search("item", None, &u, 0, 5).len(), 5);
        assert_eq!(ix.search("", None, &u, 0, 7).len(), 7);
        assert!(ix.search("item", None, &u, 0, 0).is_empty());
    }

    #[test]
    fn non_domain_match_types_use_uri_matches() {
        let mut i = item(1, "Exact", &["https://a.example.com/login"]);
        i.uris[0].match_type = Some(UriMatchType::Exact);
        let ix = SearchIndex::build(vec![i]);
        let u = UsageStats::new();
        let yes = ctx_url("https://a.example.com/login");
        let no = ctx_url("https://a.example.com/other");
        assert!(ix.search("", Some(&yes), &u, 0, 5)[0].context_match);
        assert!(!ix.search("", Some(&no), &u, 0, 5)[0].context_match);
    }

    #[test]
    fn regex_uris_compile_at_index_time_and_drop_with_the_account() {
        let other = Uuid::from_u128(2);
        let mut a = item(1, "Corp", &[r"^https://[a-z]+\.corp\.com/"]);
        a.uris[0].match_type = Some(UriMatchType::RegularExpression);
        let mut bad = item(2, "Bad", &["("]);
        bad.uris[0].match_type = Some(UriMatchType::RegularExpression);
        let mut b = item_in(other, 3, "Other", &[r"other\.com"]);
        b.uris[0].match_type = Some(UriMatchType::RegularExpression);
        let mut ix = SearchIndex::build(vec![a, bad, b]);
        // One compiled regex per valid pattern; an invalid one never matches.
        assert_eq!(ix.compiled_regexes(), 2);
        let u = UsageStats::new();
        let hits = ix.search("", Some(&ctx_url("https://x.corp.com/")), &u, 0, 5);
        assert_eq!(hits[0].id, id(1));
        assert!(hits[0].context_match);
        assert_eq!(hits.iter().filter(|h| h.context_match).count(), 1);
        // A page with userinfo never matches, regex or not.
        let evil = ctx_url("https://x.corp.com@evil.com/");
        assert!(ix
            .search("", Some(&evil), &u, 0, 5)
            .iter()
            .all(|h| !h.context_match));
        ix.remove_account(ACC);
        assert_eq!(ix.compiled_regexes(), 1);
        ix.remove_account(other);
        assert_eq!(ix.compiled_regexes(), 0);
    }

    #[test]
    fn usage_stats_serde_round_trip() {
        let mut u = UsageStats::new();
        u.record(id(1), 10);
        u.record(id(1), 20);
        let json = serde_json::to_string(&u).unwrap();
        let back: UsageStats = serde_json::from_str(&json).unwrap();
        assert_eq!(back, u);
        assert_eq!(
            back.get(id(1)),
            Some(Usage {
                count: 2,
                last_used_unix: 20
            })
        );
    }

    fn synthetic(n: usize) -> Vec<ItemSummary> {
        let words = [
            "mail", "bank", "cloud", "github", "slack", "amazon", "netflix", "server", "router",
            "istanbul", "sifre", "google", "work", "home", "shop", "travel", "cards", "tax",
        ];
        (0..n)
            .map(|i| {
                let name = format!(
                    "{} {} {}",
                    words[i % words.len()],
                    words[(i / 7) % words.len()],
                    i
                );
                let d1 = format!("https://www.site{}.com/login", i % 3000);
                let d2 = format!("https://app{}.example{}.org", i % 17, i % 2500);
                let mut s = item(i as u128 + 1, &name, &[&d1, &d2]);
                s.subtitle = Some(format!("user{i}@mail.com"));
                s.favorite = i % 50 == 0;
                s
            })
            .collect()
    }

    #[test]
    fn removed_and_replaced_entries_are_wiped() {
        let before = WIPED.with(|c| c.get());
        let mut ix = SearchIndex::build(synthetic(5));
        let acc = ix.entries[0].summary.id.account;
        let n = ix
            .entries
            .iter()
            .filter(|e| e.summary.id.account == acc)
            .count();
        ix.remove_account(acc);
        assert_eq!(WIPED.with(|c| c.get()) - before, n);
        let rest = ix.len();
        let mid = WIPED.with(|c| c.get());
        drop(ix);
        assert_eq!(WIPED.with(|c| c.get()) - mid, rest);
    }

    #[test]
    fn item_summary_zeroize_clears_text() {
        let mut s = synthetic(1).remove(0);
        s.subtitle = Some("sub".into());
        Zeroize::zeroize(&mut s);
        assert!(s.name.is_empty() && s.subtitle.is_none() && s.uris.is_empty());
    }

    #[test]
    #[ignore = "perf; run with --release"]
    fn perf_10k_items() {
        let ix = SearchIndex::build(synthetic(10_000));
        let mut usage = UsageStats::new();
        for i in (0..10_000).step_by(37) {
            usage.record(id(i as u128 + 1), 1_000 + i as u64);
        }
        let queries: Vec<String> = (0..100)
            .map(|i| match i % 5 {
                0 => format!("site{}", i * 13),
                1 => "gihtub".to_owned(),
                2 => format!("mail {}", i),
                3 => "ıstanbul".to_owned(),
                _ => format!("user{}", i * 7),
            })
            .collect();
        let ctx = ctx_url("https://www.site42.com/x");
        let run = |label: &str, qs: &[&str]| {
            let t = Instant::now();
            for i in 0..100 {
                std::hint::black_box(ix.search(qs[i % qs.len()], Some(&ctx), &usage, 100_000, 10));
            }
            let m = t.elapsed().as_secs_f64() * 1000.0 / 100.0;
            println!("PERF {label} mean {m:.3} ms");
            assert!(m < 5.0, "{label} mean {m} ms");
        };
        run("no-hit 6", &["qzxwvk"]);
        run("no-hit 8", &["qzxwvkpl"]);
        run("no-hit 8 typo-near", &["servre", "netflxi", "istanbul1"]);
        run(
            "multi-word",
            &[
                "mail bank",
                "github user12",
                "work site7 mail",
                "gihtub mail",
            ],
        );
        run("multi-word no-hit", &["mail qzxwvk"]);
        let t = Instant::now();
        for q in &queries {
            std::hint::black_box(ix.search(q, Some(&ctx), &usage, 100_000, 10));
        }
        let q_mean = t.elapsed().as_secs_f64() * 1000.0 / 100.0;
        let t = Instant::now();
        for _ in 0..100 {
            std::hint::black_box(ix.search("", Some(&ctx), &usage, 100_000, 10));
        }
        let e_mean = t.elapsed().as_secs_f64() * 1000.0 / 100.0;
        println!("PERF query mean {q_mean:.3} ms, empty+context mean {e_mean:.3} ms");
        assert!(q_mean < 5.0, "query mean {q_mean} ms");
        assert!(e_mean < 5.0, "empty query mean {e_mean} ms");
    }
}
