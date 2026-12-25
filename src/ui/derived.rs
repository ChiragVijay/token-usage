//! Everything the pages show that is derived from the usage history.
//!
//! Rendering runs on every frame that scrolls, hovers or resizes, so it must
//! never walk the history. Each derived value lives in a [`Slot`] keyed by the
//! inputs it was computed from. Rendering only reads the last finished value;
//! when the inputs change, the value is recomputed on the background executor
//! and swapped in when it lands. A newer request replaces (and cancels) an
//! older one, so results for outdated keystrokes are discarded.
use super::*;
use std::sync::Arc;
use token_usage::analytics::{Analysis, Insights};

/// The inputs every history-derived value shares.
#[derive(Clone, PartialEq)]
pub struct Scope {
    /// Bumped when the history changes, rates update, or the minute ticks.
    pub version: u64,
    pub period: Period,
    pub provider: Option<Provider>,
    pub enabled: [bool; Provider::COUNT],
}

#[derive(Clone, PartialEq)]
pub struct ActivityKey {
    pub scope: Scope,
    pub query: String,
    pub cost: CostFilter,
    pub sort: Sort,
    pub privacy: bool,
}
pub struct ActivityResult {
    /// The history the indices point into, so a newer refresh never misaligns them.
    pub snapshot: Arc<Snapshot>,
    pub indices: Vec<usize>,
    /// Events in the period before search and cost filters.
    pub total: usize,
    /// What the matching events cost, reported or estimated.
    pub cost: f64,
}
impl ActivityResult {
    pub fn records(&self) -> impl Iterator<Item = &token_usage::model::UsageRecord> {
        self.indices
            .iter()
            .map(|&index| &self.snapshot.records[index])
    }
}

pub struct Slot<K, V> {
    key: Option<K>,
    value: Option<Arc<V>>,
    wanted: Option<K>,
    task: Option<Task<()>>,
}
impl<K, V> Default for Slot<K, V> {
    fn default() -> Self {
        Self {
            key: None,
            value: None,
            wanted: None,
            task: None,
        }
    }
}
impl<K: PartialEq, V> Slot<K, V> {
    pub fn value(&self) -> Option<Arc<V>> {
        self.value.clone()
    }
}

#[derive(Default)]
pub struct Derived {
    /// The chosen range.
    pub overview: Slot<Scope, Analysis>,
    /// The last 30 days, under the limits.
    pub month: Slot<Scope, Analysis>,
    /// Today, for the limits page and the quick view.
    pub today: Slot<Scope, Analysis>,
    pub insights: Slot<Scope, Insights>,
    pub activity: Slot<ActivityKey, ActivityResult>,
}

impl Dashboard {
    /// The last finished analysis, or an empty one before the first lands.
    pub(super) fn analysis_or_empty(
        &self,
        value: Option<Arc<Analysis>>,
        period: Period,
        provider: Option<Provider>,
    ) -> Arc<Analysis> {
        value.unwrap_or_else(|| {
            Arc::new(analytics::analyze(
                &Snapshot::default(),
                &self.config,
                period,
                provider,
                self.now,
            ))
        })
    }
    pub(super) fn scope(&self, period: Period, provider: Option<Provider>) -> Scope {
        Scope {
            version: self.version,
            period,
            provider,
            enabled: self.listed_mask(),
        }
    }
    /// Agents discovery did not find stay out of dashboard totals until Settings shows them.
    pub(super) fn listed_mask(&self) -> [bool; Provider::COUNT] {
        std::array::from_fn(|index| {
            self.live.providers.get(index).is_some_and(|status| {
                token_usage::config::listed_on_dashboard(&self.config, status)
            })
        })
    }
    pub(super) fn listed_config(&self) -> Config {
        let mut config = self.config.clone();
        config.enabled = self.listed_mask();
        config
    }
    /// Requests `work` for `key` unless that key is already shown or running.
    fn schedule<K, V>(
        &mut self,
        slot: fn(&mut Derived) -> &mut Slot<K, V>,
        key: K,
        work: impl FnOnce() -> V + Send + 'static,
        on_ready: Option<fn(&mut Self)>,
        cx: &mut Context<Self>,
    ) where
        K: PartialEq + Clone + 'static,
        V: Send + Sync + 'static,
    {
        let current = slot(&mut self.derived);
        if current.wanted.as_ref() == Some(&key)
            || (current.wanted.is_none() && current.key.as_ref() == Some(&key))
        {
            return;
        }
        current.wanted = Some(key.clone());
        // Replacing the task drops the previous one, which cancels it.
        current.task = Some(cx.spawn(async move |view, cx| {
            let value = cx
                .background_executor()
                .spawn(async move {
                    let started = super::timing::start();
                    let value = work();
                    super::timing::finish(started, std::any::type_name::<V>(), 0.5);
                    value
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let current = slot(&mut view.derived);
                if current.wanted.as_ref() != Some(&key) {
                    return;
                }
                current.key = Some(key);
                current.value = Some(Arc::new(value));
                current.wanted = None;
                current.task = None;
                if let Some(on_ready) = on_ready {
                    on_ready(view);
                }
                cx.notify();
            });
        }));
    }

    fn schedule_analysis(
        &mut self,
        slot: fn(&mut Derived) -> &mut Slot<Scope, Analysis>,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        let (data, config, now) = (self.live.clone(), self.listed_config(), self.now);
        let (period, provider) = (scope.period, scope.provider);
        self.schedule(
            slot,
            scope,
            move || analytics::analyze(&data, &config, period, provider, now),
            None,
            cx,
        );
    }

    /// Requests whatever the visible page needs. Cheap when nothing changed.
    pub(super) fn ensure_derived(&mut self, cx: &mut Context<Self>) {
        let today = self.scope(Period::Today, None);
        if self.pocket.is_some() {
            self.schedule_analysis(|d| &mut d.today, today.clone(), cx);
        }
        match self.page {
            Page::Usage if self.mode == usage::Mode::Limits => {
                let month = self.scope(Period::Month, None);
                self.schedule_analysis(|d| &mut d.month, month, cx);
                self.schedule_analysis(|d| &mut d.today, today, cx);
            }
            Page::Usage => {
                let scope = self.scope(self.period, None);
                self.schedule_analysis(|d| &mut d.overview, scope.clone(), cx);
                // Projects, and what an open band says about them.
                let (data, config, now) = (self.live.clone(), self.listed_config(), self.now);
                let period = scope.period;
                self.schedule(
                    |d| &mut d.insights,
                    scope,
                    move || analytics::insights(&data, &config, period, None, now),
                    None,
                    cx,
                );
            }
            Page::Activity => self.ensure_activity(cx),
            Page::Settings => self.schedule_connections_open(cx),
        }
    }

    pub(super) fn activity_key(&self, cx: &App) -> ActivityKey {
        ActivityKey {
            scope: self.scope(self.period, self.provider),
            query: self.activity_query.read(cx).value().to_string(),
            cost: self.activity_cost,
            sort: self.activity_sort,
            privacy: self.config.privacy,
        }
    }
    pub(super) fn ensure_activity(&mut self, cx: &mut Context<Self>) {
        let key = self.activity_key(cx);
        let (data, now) = (self.live.clone(), self.now);
        let job = key.clone();
        self.schedule(
            |d| &mut d.activity,
            key,
            move || {
                let mut total = 0;
                let mut matched = data
                    .records
                    .iter()
                    .enumerate()
                    .filter(|(_, record)| {
                        job.scope.enabled[record.provider.index()]
                            && analytics::matches(record, job.scope.period, job.scope.provider, now)
                    })
                    .inspect(|_| total += 1)
                    .filter(|(_, record)| {
                        job.cost.record(record)
                            && table::matches_query(
                                &job.query,
                                &[
                                    &record.model,
                                    record.provider.name(),
                                    record.provider.key(),
                                    if job.privacy { "" } else { &record.project },
                                ],
                            )
                    })
                    .collect::<Vec<_>>();
                job.sort.activity_indexed(&mut matched);
                let cost = matched
                    .iter()
                    .filter_map(|(_, record)| analytics::record_cost(record))
                    .map(|(cost, _)| cost)
                    .sum();
                ActivityResult {
                    cost,
                    indices: matched.into_iter().map(|(index, _)| index).collect(),
                    snapshot: data,
                    total,
                }
            },
            None,
            cx,
        );
    }
}
