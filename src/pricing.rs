//! API-equivalent token pricing.
//!
//! ChatGPT session logs record tokens and no dollar amount. Rates come from
//! LiteLLM's public model table, the same source t3code prices against. A
//! provider-reported cost always wins. The result is an API-equivalent estimate,
//! not a subscription invoice.

use crate::{
    config::{data_dir, private_data_dir},
    model::{Provider, UsageRecord},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    sync::{Mutex, OnceLock, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const RATES_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";
const FRESH_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// USD per token.
#[derive(Clone, Copy, PartialEq)]
struct Rates {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
    cache_write_1h: f64,
}
/// One processing tier, with the rates a whole request moves to once its prompt
/// is longer than the threshold.
#[derive(Clone, Copy, PartialEq)]
struct TierRates {
    base: Rates,
    long: Option<(u64, Rates)>,
}
#[derive(Clone, Copy, PartialEq)]
struct ModelRate {
    standard: TierRates,
    priority: Option<TierRates>,
    flex: Option<TierRates>,
    ultrafast: Option<TierRates>,
    /// Claude fast mode multiplies every rate instead of listing its own.
    fast: Option<f64>,
}
impl ModelRate {
    fn flat(base: Rates) -> Self {
        Self {
            standard: TierRates { base, long: None },
            priority: None,
            flex: None,
            ultrafast: None,
            fast: None,
        }
    }
    fn cost(&self, record: &UsageRecord) -> f64 {
        let tokens = &record.tokens;
        let speed = record.speed.as_deref();
        let tier = match speed {
            // Codex calls API priority processing "fast".
            Some("priority" | "fast") => self.priority,
            Some("flex") => self.flex,
            Some("ultrafast") => self.ultrafast,
            _ => None,
        }
        .unwrap_or(self.standard);
        let prompt = tokens
            .input
            .saturating_add(tokens.cache_read)
            .saturating_add(tokens.cache_write);
        // A Cursor event can sum several requests, so its size says nothing
        // about the length of any one prompt.
        let rates = tier
            .long
            .or(self.standard.long)
            .filter(|(above, _)| record.provider != Provider::Cursor && prompt > *above)
            .map_or(tier.base, |(_, rates)| rates);
        let multiplier = if speed == Some("fast") && self.priority.is_none() {
            self.fast.unwrap_or(1.)
        } else {
            1.
        };
        let hour = tokens.cache_write_1h.min(tokens.cache_write);
        multiplier
            * (tokens.input as f64 * rates.input
                + tokens.cache_read as f64 * rates.cache_read
                + (tokens.cache_write - hour) as f64 * rates.cache_write
                + hour as f64 * rates.cache_write_1h
                + tokens.output as f64 * rates.output)
    }
}

#[derive(Serialize, Deserialize)]
struct RatesCache {
    fetched_at_ms: i64,
    document: Value,
}

static TABLE: OnceLock<RwLock<HashMap<String, ModelRate>>> = OnceLock::new();
static FETCH: OnceLock<Mutex<()>> = OnceLock::new();
static UPDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static FETCHED_AT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Whether the LiteLLM rate table is available for estimates.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RateState {
    Loading,
    Ready,
    Unavailable,
}

fn table() -> &'static RwLock<HashMap<String, ModelRate>> {
    TABLE.get_or_init(|| RwLock::new(HashMap::new()))
}
fn fetch_lock() -> &'static Mutex<()> {
    FETCH.get_or_init(|| Mutex::new(()))
}

/// Loads cached rates; downloads stale or missing rates only with network access enabled.
pub fn start(online: bool) {
    std::thread::spawn(move || {
        let _ = refresh_once(online);
    });
}

/// Loads rates before returning. Used by the CLI.
pub fn prepare(online: bool) {
    let _ = refresh_once(online);
}

pub fn take_updated() -> bool {
    UPDATED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

pub fn state() -> RateState {
    match STATE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => RateState::Ready,
        2 => RateState::Unavailable,
        _ => RateState::Loading,
    }
}

pub fn estimate(record: &UsageRecord) -> Option<f64> {
    let key = normalize(&record.model);
    let bare = bare_name(&key);
    if bare.is_empty()
        || unpriceable(bare)
        || (record.provider == Provider::Cursor && matches!(bare, "auto" | "default" | "vega"))
    {
        return None;
    }
    let table = table().read().ok()?;
    let cursor = (record.provider == Provider::Cursor)
        .then(|| cursor_rate(&key))
        .flatten();
    // Cursor publishes no cache-write rate for its own models. Avoid inventing
    // a price if a future response starts reporting cache-write tokens.
    if cursor.is_some() && record.tokens.cache_write > 0 {
        return None;
    }
    let rate = cursor.as_ref().or_else(|| lookup(&table, &key))?;
    Some(rate.cost(record))
}

/// Cursor-specific API-equivalent rates, USD per million tokens, checked
/// 2026-10-31: https://cursor.com/docs/models-and-pricing . Reported account
/// amounts take precedence in analytics::record_cost. Never price Auto or
/// internal routing codenames as a particular model.
fn cursor_rate(model: &str) -> Option<ModelRate> {
    let model = model.strip_prefix("cursor/").unwrap_or(model);
    let (input, output, cache_read) = match model {
        "composer-2.5" => (0.5, 2.5, 0.2),
        "composer-2.5-fast" => (3., 15., 0.5),
        _ => {
            let model = model.strip_prefix("cursor-").unwrap_or(model);
            let (version, suffix) = ["grok-4.5", "grok-4.6", "grok-4.7"]
                .into_iter()
                .find_map(|base| model.strip_prefix(base).map(|suffix| (base, suffix)))?;
            let modifiers = suffix
                .strip_prefix('-')
                .unwrap_or(suffix)
                .split('-')
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>();
            if !suffix.is_empty() && !suffix.starts_with('-') {
                return None;
            }
            if modifiers
                .iter()
                .any(|v| !matches!(*v, "low" | "medium" | "high" | "xhigh" | "fast" | "500k"))
            {
                return None;
            }
            let fast = modifiers.contains(&"fast");
            let large = modifiers.contains(&"500k");
            if large && version != "grok-4.7" {
                return None;
            }
            match (large, fast) {
                (true, true) => (6., 18., 1.5),
                (true, false) | (false, true) => {
                    (4., if version == "grok-4.5" { 18. } else { 12. }, 1.)
                }
                (false, false) => (2., 6., 0.5),
            }
        }
    };
    Some(ModelRate::flat(Rates {
        input: input / 1e6,
        output: output / 1e6,
        cache_read: cache_read / 1e6,
        cache_write: 0.,
        cache_write_1h: 0.,
    }))
}

fn refresh_once(online: bool) -> Result<()> {
    let _guard = fetch_lock()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if rates_are_fresh() {
        return Ok(());
    }
    if let Some((fetched_at, document)) = read_cache(online).ok().flatten() {
        install(parse_rate_table(&document));
        remember(fetched_at);
        return Ok(());
    }
    if !online {
        mark(RateState::Unavailable);
        return Ok(());
    }
    match fetch_document() {
        Ok(document) => {
            let fetched_at = write_cache(&document).unwrap_or_else(|_| now_ms());
            install(parse_rate_table(&document));
            remember(fetched_at);
        }
        Err(_) => {
            if let Some((fetched_at, document)) = read_cache(false).ok().flatten() {
                install(parse_rate_table(&document));
                remember(fetched_at);
            } else {
                mark(RateState::Unavailable);
            }
        }
    }
    Ok(())
}

fn rates_are_fresh() -> bool {
    let fetched_at = FETCHED_AT.load(std::sync::atomic::Ordering::Relaxed);
    fetched_at > 0
        && state() == RateState::Ready
        && now_ms().saturating_sub(fetched_at) <= FRESH_FOR.as_millis() as i64
}

fn remember(fetched_at: i64) {
    FETCHED_AT.store(fetched_at, std::sync::atomic::Ordering::Relaxed);
}

fn install(rates: HashMap<String, ModelRate>) {
    if rates.is_empty() {
        mark(RateState::Unavailable);
        return;
    }
    *table().write().unwrap_or_else(|poison| poison.into_inner()) = rates;
    mark(RateState::Ready);
}

fn mark(state: RateState) {
    STATE.store(
        match state {
            RateState::Loading => 0,
            RateState::Ready => 1,
            RateState::Unavailable => 2,
        },
        std::sync::atomic::Ordering::Relaxed,
    );
    UPDATED.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn cache_path() -> Result<std::path::PathBuf> {
    Ok(data_dir()?.join("usage-model-rates.json"))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn read_cache(fresh_only: bool) -> Result<Option<(i64, Value)>> {
    let path = cache_path()?;
    if !path.exists() {
        return Ok(None);
    }
    let cache: RatesCache = serde_json::from_slice(&crate::input::read(
        fs::File::open(&path)?,
        crate::input::PRICE_BYTES * 2,
    )?)?;
    if fresh_only && now_ms().saturating_sub(cache.fetched_at_ms) > FRESH_FOR.as_millis() as i64 {
        return Ok(None);
    }
    Ok(Some((cache.fetched_at_ms, cache.document)))
}

fn write_cache(document: &Value) -> Result<i64> {
    let path = private_data_dir()?.join("usage-model-rates.json");
    let fetched_at = now_ms();
    let cache = RatesCache {
        fetched_at_ms: fetched_at,
        document: document.clone(),
    };
    crate::storage::atomic_write(&path, &serde_json::to_vec(&cache)?)?;
    Ok(fetched_at)
}

fn fetch_document() -> Result<Value> {
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(10))
        .build()?;
    let response = client
        .get(RATES_URL)
        .header("Accept", "application/json")
        .send()
        .context("model rates could not be downloaded")?
        .error_for_status()?;
    crate::input::json(response, crate::input::PRICE_BYTES)
}

fn parse_rate_table(document: &Value) -> HashMap<String, ModelRate> {
    let mut table = HashMap::new();
    let Some(entries) = document.as_object() else {
        return table;
    };
    for (name, raw) in entries {
        let Some(entry) = raw.as_object() else {
            continue;
        };
        let Some(standard) = tier_rates(name, entry, "") else {
            continue;
        };
        let key = normalize(name);
        if key.is_empty() {
            continue;
        }
        let claude = key.contains("claude");
        table.insert(
            key,
            ModelRate {
                standard,
                priority: tier_rates(name, entry, "_priority"),
                flex: tier_rates(name, entry, "_flex"),
                ultrafast: tier_rates(name, entry, "_ultrafast"),
                // Anthropic lists fast mode at twice the standard rate; the
                // table can lag behind a new model.
                fast: finite(
                    entry
                        .get("provider_specific_entry")
                        .and_then(|extra| extra.get("fast")),
                )
                .or(claude.then_some(2.)),
            },
        );
    }
    let mut aliases: HashMap<String, Option<ModelRate>> = HashMap::new();
    for (key, rate) in &table {
        let alias = bare_name(key);
        if alias.is_empty() || alias == key || table.contains_key(alias) {
            continue;
        }
        // Resellers disagree about Gemini, or leave out its price for cached
        // input. Google's own listing decides wherever there is one.
        if let Some(rate) = google_rate(&table, alias) {
            aliases.insert(alias.to_owned(), Some(rate));
            continue;
        }
        match aliases.get(alias) {
            None => {
                aliases.insert(alias.to_owned(), Some(*rate));
            }
            Some(Some(held)) if held == rate => {}
            Some(_) => {
                aliases.insert(alias.to_owned(), None);
            }
        }
    }
    for (alias, rate) in aliases {
        if let Some(rate) = rate {
            table.insert(alias, rate);
        }
    }
    table
}

/// What Google itself lists for a Gemini model, released or as a preview.
fn google_rate(table: &HashMap<String, ModelRate>, model: &str) -> Option<ModelRate> {
    if !model.starts_with("gemini-") {
        return None;
    }
    ["", "-preview"].iter().find_map(|stage| {
        ["gemini/", "vertex_ai/", ""]
            .iter()
            .find_map(|seller| table.get(&format!("{seller}{model}{stage}")))
            .copied()
    })
}

/// Reads `input_cost_per_token{suffix}` and its companions.
fn rates(name: &str, entry: &serde_json::Map<String, Value>, suffix: &str) -> Option<Rates> {
    let field = |key: &str| finite(entry.get(&format!("{key}{suffix}")));
    let input = field("input_cost_per_token")?;
    let cache_write = field("cache_creation_input_token_cost").unwrap_or(input);
    Some(Rates {
        input,
        output: field("output_cost_per_token")?,
        cache_read: field("cache_read_input_token_cost").unwrap_or(input),
        cache_write,
        cache_write_1h: field("cache_creation_input_token_cost_above_1hr").unwrap_or(
            if name.contains("claude") {
                input * 2.
            } else {
                cache_write
            },
        ),
    })
}
fn tier_rates(name: &str, entry: &serde_json::Map<String, Value>, tier: &str) -> Option<TierRates> {
    let long = entry
        .keys()
        .filter_map(|key| {
            key.strip_prefix("input_cost_per_token_above_")?
                .strip_suffix(tier)?
                .strip_suffix("k_tokens")?
                .parse::<u64>()
                .ok()
        })
        .min()
        .and_then(|above| {
            let rates = rates(name, entry, &format!("_above_{above}k_tokens{tier}"))?;
            Some((above.checked_mul(1000)?, rates))
        });
    Some(TierRates {
        base: rates(name, entry, tier)?,
        long,
    })
}

fn lookup<'a>(table: &'a HashMap<String, ModelRate>, model: &str) -> Option<&'a ModelRate> {
    let key = normalize(model);
    if let Some(rate) = table.get(&key) {
        return Some(rate);
    }
    for name in [key.as_str(), bare_name(&key)] {
        if let Some(rest) = name.strip_prefix("gpt-daybreak-") {
            let alias = format!("daybreak-{rest}");
            if let Some(rate) = table.get(&alias) {
                return Some(rate);
            }
        }
    }
    // Google serves some released names under their preview listing only.
    if bare_name(&key).starts_with("gemini-") {
        return table.get(&format!("{key}-preview"));
    }
    None
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|rate| rate.is_finite() && *rate >= 0.0)
}

fn normalize(model: &str) -> String {
    let trimmed = model.trim().to_ascii_lowercase();
    match trimmed.find('[') {
        Some(index) => trimmed[..index].to_owned(),
        None => trimmed,
    }
}

fn bare_name(key: &str) -> &str {
    key.rsplit_once('/').map(|(_, name)| name).unwrap_or(key)
}

fn unpriceable(bare: &str) -> bool {
    matches!(
        bare,
        "<synthetic>" | "synthetic" | "opus" | "sonnet" | "haiku" | "fable"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cursor_models_use_their_own_rates_and_cache_discounts() {
        for (name, expected) in [
            ("composer-2.5", (0.5, 2.5, 0.2)),
            ("composer-2.5-fast", (3., 15., 0.5)),
            ("cursor-grok-4.5-medium-fast", (4., 18., 1.)),
            ("grok-4.6-fast-high", (4., 12., 1.)),
            ("grok-4.7-xhigh", (2., 6., 0.5)),
            ("grok-4.7-500k-fast", (6., 18., 1.5)),
        ] {
            let rate = cursor_rate(name).unwrap().standard.base;
            assert!((rate.input * 1e6 - expected.0).abs() < 1e-9);
            assert!((rate.output * 1e6 - expected.1).abs() < 1e-9);
            assert!((rate.cache_read * 1e6 - expected.2).abs() < 1e-9);
        }
        for name in [
            "auto",
            "default",
            "vega",
            "grok-4.70",
            "grok-4.7-unknown",
            "grok-4.6-500k",
            "composer-2",
        ] {
            assert!(cursor_rate(name).is_none(), "{name}");
        }
    }

    #[test]
    fn cursor_estimates_work_offline_and_do_not_price_another_provider() {
        let mut record = UsageRecord {
            id: "test".into(),
            provider: Provider::Cursor,
            timestamp: chrono::Utc::now(),
            model: "composer-2.5".into(),
            session: String::new(),
            project: String::new(),
            tokens: crate::model::Tokens {
                input: 1_000_000,
                output: 1_000_000,
                cache_read: 1_000_000,
                cache_write: 0,
                cache_write_1h: 0,
            },
            speed: None,
            reported_cost: None,
            source: String::new(),
        };
        assert!((estimate(&record).unwrap() - 3.2).abs() < 1e-9);
        for name in ["auto", "cursor/auto", "default", "vega"] {
            record.model = name.into();
            assert_eq!(estimate(&record), None);
        }
        record.model = "composer-2.5".into();
        record.tokens.cache_write = 10;
        assert_eq!(estimate(&record), None);
        record.provider = Provider::Claude;
        assert_eq!(estimate(&record), None);
    }

    #[test]
    fn prices_uncached_cached_and_output_tokens() {
        let table = parse_rate_table(&json!({
            "gpt-5.4": {
                "input_cost_per_token": 0.0000025,
                "output_cost_per_token": 0.000015,
                "cache_read_input_token_cost": 0.00000025
            }
        }));
        let rate = lookup(&table, "gpt-5.4").unwrap().standard.base;
        let cost = 1_000_000.0 * rate.input
            + 1_000_000.0 * rate.cache_read
            + 0.0
            + 1_000_000.0 * rate.output;
        assert!((cost - 17.75).abs() < 1e-9);
        assert!(lookup(&table, "GPT-5.4").is_some());
    }

    #[test]
    fn keeps_provider_keys_distinct_and_aliases_only_when_rates_agree() {
        let table = parse_rate_table(&json!({
            "gpt-5": {"input_cost_per_token": 1.0, "output_cost_per_token": 2.0, "cache_read_input_token_cost": 0.1},
            "replicate/openai/gpt-5": {"input_cost_per_token": 9.0, "output_cost_per_token": 9.0},
            "openai/other-model": {"input_cost_per_token": 3.0, "output_cost_per_token": 4.0},
            "together/other-model": {"input_cost_per_token": 8.0, "output_cost_per_token": 8.0}
        }));
        assert_eq!(
            lookup(&table, "gpt-5").unwrap().standard.base.cache_read,
            0.1
        );
        assert_eq!(
            lookup(&table, "replicate/openai/gpt-5")
                .unwrap()
                .standard
                .base
                .input,
            9.0
        );
        assert!(lookup(&table, "other-model").is_none());
    }

    #[test]
    fn gemini_models_use_googles_own_listing_when_resellers_disagree() {
        let table = parse_rate_table(&json!({
            "gemini/gemini-4-argon": {"input_cost_per_token": 2.0, "output_cost_per_token": 9.0, "cache_read_input_token_cost": 0.2},
            "vertex_ai/gemini-4-argon": {"input_cost_per_token": 2.0, "output_cost_per_token": 9.0, "cache_read_input_token_cost": 0.2},
            "reseller/google/gemini-4-argon": {"input_cost_per_token": 3.0, "output_cost_per_token": 12.0},
            "vertex_ai/gemini-3-pro-preview": {"input_cost_per_token": 2.0, "output_cost_per_token": 12.0, "cache_read_input_token_cost": 0.2},
            "reseller/google/gemini-3-pro": {"input_cost_per_token": 2.0, "output_cost_per_token": 12.0}
        }));
        for name in ["gemini-4-argon", "gemini-3-pro"] {
            let base = lookup(&table, name).expect(name).standard.base;
            assert_eq!((base.input, base.cache_read), (2.0, 0.2), "{name}");
        }
        // A reseller's own name keeps the reseller's price.
        let reseller = lookup(&table, "reseller/google/gemini-4-argon").unwrap();
        assert_eq!(reseller.standard.base.input, 3.0);
    }

    #[test]
    fn maps_daybreak_aliases_and_skips_ambiguous_family_names() {
        let table = parse_rate_table(&json!({
            "daybreak-blue-latest": {"input_cost_per_token": 1.0, "output_cost_per_token": 2.0}
        }));
        assert!(lookup(&table, "gpt-daybreak-blue-latest").is_some());
        assert!(lookup(&table, "opus").is_none() || unpriceable("opus"));
    }

    #[test]
    fn drops_half_specified_rates() {
        let table = parse_rate_table(&json!({
            "partial": {"input_cost_per_token": 1.0}
        }));
        assert!(table.is_empty());
    }

    fn priced(
        provider: Provider,
        tokens: crate::model::Tokens,
        speed: Option<&str>,
    ) -> UsageRecord {
        UsageRecord {
            id: "test".into(),
            provider,
            timestamp: chrono::Utc::now(),
            model: String::new(),
            session: String::new(),
            project: String::new(),
            tokens,
            speed: speed.map(Into::into),
            reported_cost: None,
            source: String::new(),
        }
    }

    #[test]
    fn hour_long_cache_writes_cost_more_than_five_minute_ones() {
        let table = parse_rate_table(&json!({
            "claude-listed": {"input_cost_per_token": 4e-6, "output_cost_per_token": 2e-5,
                "cache_read_input_token_cost": 2e-7, "cache_creation_input_token_cost": 5e-6,
                "cache_creation_input_token_cost_above_1hr": 8e-6},
            "claude-unlisted": {"input_cost_per_token": 4e-6, "output_cost_per_token": 2e-5,
                "cache_creation_input_token_cost": 5e-6}
        }));
        let record = priced(
            Provider::Claude,
            crate::model::Tokens {
                cache_write: 1_000_000,
                cache_write_1h: 600_000,
                ..Default::default()
            },
            None,
        );
        for name in ["claude-listed", "claude-unlisted"] {
            let cost = lookup(&table, name).unwrap().cost(&record);
            assert!((cost - (0.4 * 5. + 0.6 * 8.)).abs() < 1e-9, "{name} {cost}");
        }
    }

    #[test]
    fn a_long_prompt_moves_the_whole_request_to_the_long_context_rate() {
        let table = parse_rate_table(&json!({
            "claude-haiku-5-5": {"input_cost_per_token": 1e-7, "output_cost_per_token": 5e-7,
                "cache_read_input_token_cost": 1e-8, "cache_creation_input_token_cost": 1.25e-7,
                "input_cost_per_token_above_100k_tokens": 5e-7,
                "output_cost_per_token_above_100k_tokens": 2.5e-6,
                "cache_read_input_token_cost_above_100k_tokens": 5e-8,
                "input_cost_per_token_above_100k_tokens_batches": 2.5e-7}
        }));
        let rate = lookup(&table, "claude-haiku-5-5").unwrap();
        let mut record = priced(
            Provider::Claude,
            crate::model::Tokens {
                input: 10_000,
                cache_read: 90_000,
                output: 1_000,
                ..Default::default()
            },
            None,
        );
        assert!((rate.cost(&record) - 0.0024).abs() < 1e-12);
        record.tokens.cache_read = 90_001;
        let expected = 0.005 + 90_001. * 5e-8 + 0.0025;
        assert!((rate.cost(&record) - expected).abs() < 1e-12);
        record.provider = Provider::Cursor;
        assert!(rate.cost(&record) < 0.003);
    }

    #[test]
    fn faster_and_slower_processing_use_their_own_rates() {
        let table = parse_rate_table(&json!({
            "gpt-6.2-sol": {"input_cost_per_token": 2e-6, "output_cost_per_token": 1e-5,
                "input_cost_per_token_priority": 4e-6, "output_cost_per_token_priority": 2e-5,
                "input_cost_per_token_flex": 1e-6, "output_cost_per_token_flex": 5e-6,
                "input_cost_per_token_ultrafast": 6e-6, "output_cost_per_token_ultrafast": 3e-5,
                "input_cost_per_token_above_272k_tokens": 4e-6,
                "output_cost_per_token_above_272k_tokens": 1.5e-5,
                "input_cost_per_token_above_272k_tokens_priority": 8e-6,
                "output_cost_per_token_above_272k_tokens_priority": 3e-5},
            "claude-opus-5-6": {"input_cost_per_token": 4e-6, "output_cost_per_token": 2e-5}
        }));
        let tokens = crate::model::Tokens {
            input: 100_000,
            output: 10_000,
            ..Default::default()
        };
        let cost = |model: &str, tokens: &crate::model::Tokens, speed| {
            lookup(&table, model)
                .unwrap()
                .cost(&priced(Provider::Codex, tokens.clone(), speed))
        };
        for (speed, expected) in [
            (None, 0.3),
            (Some("default"), 0.3),
            (Some("priority"), 0.6),
            (Some("fast"), 0.6),
            (Some("flex"), 0.15),
            (Some("ultrafast"), 0.9),
        ] {
            let cost = cost("gpt-6.2-sol", &tokens, speed);
            assert!((cost - expected).abs() < 1e-9, "{speed:?} {cost}");
        }
        assert!((cost("claude-opus-5-6", &tokens, Some("fast")) - 1.2).abs() < 1e-9);
        assert!((cost("claude-opus-5-6", &tokens, None) - 0.6).abs() < 1e-9);
        let long = crate::model::Tokens {
            input: 300_000,
            ..Default::default()
        };
        assert!((cost("gpt-6.2-sol", &long, Some("priority")) - 2.4).abs() < 1e-9);
    }

    #[test]
    fn released_gemini_names_fall_back_to_their_preview_listing() {
        let table = parse_rate_table(&json!({
            "gemini-3.1-pro-preview": {"input_cost_per_token": 2e-6, "output_cost_per_token": 1.2e-5}
        }));
        assert!(lookup(&table, "gemini-3.1-pro").is_some());
        assert!(lookup(&table, "gemini-3.2-pro").is_none());
    }
}
