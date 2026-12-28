//! What to say about each tool's allowance: the headline, the state of a band
//! and the facts inside an open one. Words only, no drawing, so all of it is
//! tested here.
use chrono::{DateTime, Duration, Local, Utc};
use token_usage::{
    alerts::{Alert, Kind},
    analytics,
    config::Config,
    model::{LimitWindow, Provider, ProviderStatus},
    runway::{self, Forecast},
};

/// One tool's limits, ready to draw.
#[derive(Clone)]
pub struct LimitRow {
    pub provider: Provider,
    pub plan: String,
    pub session: Option<LimitWindow>,
    pub main: Option<LimitWindow>,
    /// Every other window the tool reports, such as a weekly limit for one model.
    pub more: Vec<LimitWindow>,
    pub forecast: Forecast,
    /// When the numbers were read, if that was not in the last refresh.
    pub old: Option<DateTime<Utc>>,
    pub gap: Option<Gap>,
}

/// Why a tool has no limit to show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gap {
    /// The first check has not come back yet.
    Checking,
    /// Online checks are off in Settings.
    Offline,
    SignIn,
    /// The tool's own command is missing or too old to be asked.
    Tool,
    /// The check failed for another reason; it is tried again on refresh.
    Failed,
    /// The tool answered and has no limit.
    NoLimit,
    /// OpenCode without a key for Go, the only plan of its that has limits.
    NoKey,
}

/// Why a tool without a main limit has none.
pub fn gap(status: &ProviderStatus, online: bool, checking: bool) -> Gap {
    let detail = status.detail.to_lowercase();
    if !online {
        Gap::Offline
    } else if status.checked_at.is_some() && !status.stale {
        if status.provider == Provider::OpenCode && status.account_fingerprint.is_none() {
            Gap::NoKey
        } else {
            Gap::NoLimit
        }
    } else if checking {
        Gap::Checking
    } else if detail.contains("command-line tool") {
        Gap::Tool
    } else if ["could not", "returned", "retained", "did not report"]
        .iter()
        .any(|failure| detail.contains(failure))
    {
        Gap::Failed
    } else {
        Gap::SignIn
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Spent {
        back: DateTime<Utc>,
    },
    Runs {
        out: DateTime<Utc>,
        back: DateTime<Utc>,
    },
    /// Runs out so shortly before the reset that it might last after all.
    Close {
        out: DateTime<Utc>,
        reset: DateTime<Utc>,
    },
    Lasts {
        reset: DateTime<Utc>,
    },
    /// Not known yet, or not knowable, whether it lasts.
    Unsure {
        reset: DateTime<Utc>,
    },
    /// The reset has passed since the last check.
    Reset,
    NoDate,
    Gap(Gap),
}

impl LimitRow {
    pub fn new(
        status: &ProviderStatus,
        config: &Config,
        plan: String,
        checking: bool,
        now: DateTime<Utc>,
    ) -> Self {
        let main = runway::binding(status, now).cloned();
        let session = runway::session(status).cloned();
        let more = status
            .limits
            .iter()
            .filter(|limit| {
                [&main, &session]
                    .into_iter()
                    .flatten()
                    .all(|shown| shown.label != limit.label)
            })
            .cloned()
            .collect();
        let forecast = main
            .as_ref()
            .map_or(Forecast::Unknown, |limit| runway::forecast(limit, now));
        let gap = main.is_none().then(|| gap(status, config.online, checking));
        // A reading kept from an earlier check says so once it is worth knowing.
        let old = status
            .checked_at
            .filter(|at| status.stale && !checking && now - *at > Duration::minutes(15));
        Self {
            provider: status.provider,
            plan,
            session,
            main,
            more,
            forecast,
            old,
            gap,
        }
    }
    pub fn name(&self) -> &'static str {
        self.provider.account_name()
    }
    /// What runs out: the tool, or the part of it that the main allowance covers.
    pub fn subject(&self) -> String {
        subject(self.provider, self.main.as_ref())
    }
    /// When the main allowance runs out, if that is before its reset.
    pub fn out_at(&self) -> Option<DateTime<Utc>> {
        match self.forecast {
            Forecast::RunsOut(at) => Some(at),
            _ => None,
        }
    }
    pub fn state(&self, now: DateTime<Utc>) -> State {
        let Some(limit) = &self.main else {
            return State::Gap(self.gap.unwrap_or(Gap::NoLimit));
        };
        match (limit.resets_at, self.forecast) {
            (None, _) => State::NoDate,
            (Some(reset), _) if reset <= now => State::Reset,
            (Some(back), Forecast::RunsOut(_)) if limit.remaining() <= 0. => State::Spent { back },
            (Some(back), Forecast::RunsOut(out)) => State::Runs { out, back },
            (Some(reset), Forecast::Close(out)) => State::Close { out, reset },
            (Some(reset), Forecast::Lasts) => State::Lasts { reset },
            (Some(reset), Forecast::TooEarly | Forecast::Unknown) => State::Unsure { reset },
        }
    }
    /// How much of the main allowance is left, 0 to 100. Full once it has reset.
    pub fn left(&self, now: DateTime<Utc>) -> Option<f64> {
        self.main.as_ref().map(|limit| {
            if limit.expired(now) {
                100.
            } else {
                limit.remaining()
            }
        })
    }
    /// How much of the window is still to come, 0 to 100. Over a bar this is the
    /// dotted line: a fill that stops short of it runs out before the reset.
    pub fn time_left(&self, now: DateTime<Utc>) -> Option<f64> {
        let limit = self.main.as_ref().filter(|limit| limit.remaining() > 0.)?;
        let (reset, minutes) = (limit.resets_at?, limit.duration_minutes?);
        let share = (reset - now).num_seconds() as f64 / (minutes as f64 * 60.) * 100.;
        (reset > now && share <= 100.).then_some(share)
    }
    /// The short window is used up, so the tool has to wait even if the week lasts.
    fn paused(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let session = self.session.as_ref()?;
        session
            .resets_at
            .filter(|at| *at > now && session.remaining() <= 0.)
    }
    /// "Max 5x, weekly".
    pub fn terms(&self) -> String {
        let kind = self
            .main
            .as_ref()
            .map(|limit| lower_first(&limit_name(&limit.label).replace(" credits", "")))
            .unwrap_or_default();
        match (self.plan.is_empty(), kind.is_empty()) {
            (false, false) => format!("{}, {kind}", self.plan),
            (true, _) => kind,
            (false, true) => self.plan.clone(),
        }
    }
    /// The one phrase on the band. `short` is for the quick view.
    pub fn says(&self, now: DateTime<Utc>, short: bool) -> String {
        match self.state(now) {
            State::Spent { back } => format!("Used up, resets {}", day_or_time(back, now)),
            State::Runs { out, .. } if short => {
                format!("Runs out {}", day_or_time(rounded(out, now), now))
            }
            State::Runs { out, back } => runs_out_and_resets(rounded(out, now), back, now),
            State::Close { .. } if short => "Might just last".into(),
            State::Close { reset, .. } => {
                format!("Might just last, resets {}", days_to(reset, now))
            }
            State::Lasts { reset } if short => format!("Lasts, resets {}", days_to(reset, now)),
            State::Lasts { reset } => format!("Lasts until it resets {}", days_to(reset, now)),
            State::Unsure { reset } => format!("Resets {}", days_to(reset, now)),
            State::Reset if short => "Just reset".into(),
            State::Reset => "Reset since the last check".into(),
            State::NoDate => "No reset date".into(),
            State::Gap(gap) => match (gap, short) {
                (Gap::Checking, _) => "Checking".into(),
                (Gap::Offline, true) => "Checks are off".into(),
                (Gap::Offline, false) => "Online checks are off in Settings".into(),
                (Gap::SignIn, true) => "Signed out".into(),
                (Gap::SignIn, false) => {
                    format!("Signed out. Sign in with {}.", sign_in(self.provider))
                }
                (Gap::Tool, true) => "Needs setup".into(),
                (Gap::Tool, false) => format!(
                    "Install or update the {} command-line tool, then refresh.",
                    self.name()
                ),
                (Gap::Failed, true) => "Not checked".into(),
                (Gap::Failed, false) => "The check failed. Refresh to try again.".into(),
                (Gap::NoLimit, true) => "No limit".into(),
                (Gap::NoLimit, false) => "No limit reported".into(),
                (Gap::NoKey, true) => "No Go key".into(),
                (Gap::NoKey, false) => "No Go key. Connect OpenCode Go to see limits.".into(),
            },
        }
    }
    pub fn group(&self, now: DateTime<Utc>) -> Group {
        match self.state(now) {
            State::Spent { .. } | State::Runs { .. } => Group::Early,
            State::Gap(Gap::SignIn | Gap::Tool | Gap::Failed | Gap::Offline) => Group::Needs,
            State::Gap(Gap::NoLimit | Gap::NoKey) => Group::Free,
            _ => Group::Room,
        }
    }
    /// A state that wants attention, drawn in the warning color.
    pub fn alarm(&self, now: DateTime<Utc>) -> bool {
        matches!(
            self.state(now),
            State::Spent { .. }
                | State::Runs { .. }
                | State::Gap(Gap::SignIn | Gap::Tool | Gap::Failed)
        )
    }
    /// The numbers behind the phrase, for the card on a band and inside an open one.
    pub fn details(&self, now: DateTime<Utc>) -> Vec<Fact> {
        let mut facts = vec![];
        let Some(limit) = self.main.as_ref().filter(|limit| !limit.expired(now)) else {
            return facts;
        };
        if let Some(left) = self.time_left(now) {
            let kind = period(limit.duration_minutes);
            facts.push(fact(
                "Dotted line, time left",
                format!("{} of the {kind}", percent(left)),
                "",
            ));
        }
        if let Some(credits) = &limit.credits {
            facts.push(fact(
                "Credits left",
                format!(
                    "{} of {}",
                    amount((credits.limit - credits.used).max(0.)),
                    amount(credits.limit)
                ),
                "",
            ));
        }
        let state = self.state(now);
        if let State::Runs { out, .. } | State::Close { out, .. } = state {
            let out = rounded(out, now);
            let about = if days(out, now) == 0 {
                local(out, "About %H:%M today")
            } else {
                format!("About {}", exact(out, now))
            };
            let name = if matches!(state, State::Close { .. }) {
                "Might run out"
            } else {
                "Runs out"
            };
            facts.push(fact(name, about, ""));
        }
        if let Some(reset) = limit.resets_at {
            facts.push(fact("Resets", exact(reset, now), ""));
        }
        if self.forecast == Forecast::TooEarly {
            facts.push(fact("Will it last?", "Too early to tell", ""));
        }
        if matches!(
            state,
            State::Runs { .. } | State::Close { .. } | State::Lasts { .. }
        ) && let Some((can, been)) = pace(limit, now)
        {
            facts.push(fact("To last until the reset", can, ""));
            facts.push(fact("Used so far", been, ""));
        }
        facts
    }
    /// Everything inside an open band: the details, then the other windows.
    pub fn facts(&self, now: DateTime<Utc>) -> Vec<Fact> {
        let mut facts = self.details(now);
        for limit in self.more.iter().chain(&self.session) {
            facts.push(fact(
                limit_name(&limit.label),
                if limit.expired(now) {
                    "100% left".into()
                } else {
                    format!("{} left", percent(limit.remaining()))
                },
                match limit.resets_at {
                    Some(at) if at > now => format!("Resets {}", when(at, now)),
                    Some(_) => "Just reset".into(),
                    None => String::new(),
                },
            ));
        }
        facts
    }
}

/// The order of the bands.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Group {
    /// Runs out before it resets.
    Early,
    /// Waits for the person to do something.
    Needs,
    /// Has something left, and no warning.
    Room,
    /// Tools that report usage but no limit.
    Free,
}

pub struct Fact {
    pub name: String,
    pub value: String,
    pub note: String,
}
fn fact(name: impl Into<String>, value: impl Into<String>, note: impl Into<String>) -> Fact {
    Fact {
        name: name.into(),
        value: value.into(),
        note: note.into(),
    }
}

/// Soonest to run out first, then tools that need something, then the least left.
pub fn sort(rows: &mut [LimitRow], now: DateTime<Utc>) {
    let key = |row: &LimitRow| {
        (
            row.group(now),
            row.out_at().map_or(i64::MAX, |at| at.timestamp()),
            row.left(now).unwrap_or(100.) as i64,
        )
    };
    rows.sort_by_key(key);
}

/// The answer in words: what runs out, when, and which tool has room.
pub fn headline(rows: &[LimitRow], now: DateTime<Utc>) -> (String, String) {
    let paused = rows
        .iter()
        .filter(|row| !matches!(row.state(now), State::Spent { .. }))
        .filter_map(|row| row.paused(now).map(|at| (row, at)))
        .min_by_key(|(_, at)| *at);
    let mut spent = vec![];
    let mut early = vec![];
    for row in rows {
        match row.state(now) {
            State::Spent { back } => spent.push((row, back)),
            State::Runs { out, back } => early.push((row, rounded(out, now), back)),
            _ => {}
        }
    }
    spent.sort_by_key(|(_, back)| *back);
    early.sort_by_key(|(_, out, _)| *out);
    let room = rows
        .iter()
        .filter(|row| {
            matches!(
                row.state(now),
                State::Lasts { .. } | State::Unsure { .. } | State::Reset
            ) && row.paused(now).is_none()
        })
        .max_by(|a, b| {
            a.left(now)
                .unwrap_or(0.)
                .total_cmp(&b.left(now).unwrap_or(0.))
        })
        .map(|row| {
            format!(
                "{} has the most room, {} left.",
                row.name(),
                percent(row.left(now).unwrap_or(0.))
            )
        });
    let mut notes = vec![];
    let title = if let Some((row, back)) = spent.first() {
        if spent.len() == 1 {
            notes.push(format!("It resets {}.", when(*back, now)));
            format!("{} is used up", row.subject())
        } else {
            notes.push(format!(
                "{} resets first, {}.",
                row.subject(),
                when(*back, now)
            ));
            format!(
                "{} are used up",
                names(spent.iter().map(|(row, _)| row.subject()))
            )
        }
    } else if let Some((row, back)) = paused {
        notes.push("Its short limit is used up. The longer one is not.".into());
        let subject = subject(row.provider, row.session.as_ref());
        format!(
            "{subject} is {} until {}",
            if subject == row.name() {
                "paused"
            } else {
                "used up"
            },
            when(back, now).replace("today ", "")
        )
    } else if !early.is_empty() {
        let (row, out, back) = early.remove(0);
        if day(out) == day(now) {
            notes.push(format!("It resets {}.", when(back, now)));
        }
        format!("{} runs out {}", row.subject(), on_day(out, now))
    } else {
        quiet_title(rows, now, &mut notes)
    };
    match early.as_slice() {
        [] => {}
        [(row, out, _)] => notes.push(format!("{} runs out {}.", row.subject(), on_day(*out, now))),
        more => notes.push(format!(
            "{} also run out early.",
            names(more.iter().map(|(row, _, _)| row.subject()))
        )),
    }
    notes.extend(room);
    (title, notes.join(" "))
}

/// The headline when nothing is running out. It only says that something lasts
/// when that is known.
fn quiet_title(rows: &[LimitRow], now: DateTime<Utc>, notes: &mut Vec<String>) -> String {
    let lasts = |row: &&LimitRow| matches!(row.state(now), State::Lasts { .. } | State::Reset);
    let known = rows.iter().filter(lasts).count();
    let all = rows.iter().filter(|row| row.main.is_some()).count();
    let close = rows
        .iter()
        .filter(|row| matches!(row.state(now), State::Close { .. }))
        .map(|row| row.subject())
        .collect::<Vec<_>>();
    let early = rows
        .iter()
        .filter(|row| {
            row.forecast == Forecast::TooEarly && matches!(row.state(now), State::Unsure { .. })
        })
        .map(|row| row.name())
        .collect::<Vec<_>>();
    if all == 0 {
        "No limits to show yet".into()
    } else if known == all {
        "Everything lasts until it resets".into()
    } else if early.len() == all {
        "Too early to tell what will last".into()
    } else {
        if !early.is_empty() {
            notes.push(format!(
                "It is too early to tell for {}.",
                names(early.into_iter())
            ));
        }
        if close.is_empty() {
            "Nothing is on track to run out".into()
        } else {
            format!("{} might just last", names(close.into_iter()))
        }
    }
}

/// A system notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// Shown when alerts are switched on and there is nothing to warn about.
pub fn alerts_are_on() -> Notice {
    Notice {
        title: "Alerts are on".into(),
        body: "You will hear from Token Usage when a tool is set to run out early.".into(),
    }
}

/// The notifications for what just happened: at most one for warnings and one
/// for resets, however many tools they are about.
pub fn notices(alerts: &[Alert], privacy: bool, now: DateTime<Utc>) -> Vec<Notice> {
    let (back, mut early): (Vec<_>, Vec<_>) =
        alerts.iter().partition(|alert| alert.kind == Kind::Reset);
    // What is gone first, then the soonest to go.
    early.sort_by_key(|alert| match alert.kind {
        Kind::RunsOut(at) => at,
        _ => now,
    });
    [warning(&early, privacy, now), returned(&back, privacy)]
        .into_iter()
        .flatten()
        .collect()
}
fn warning(alerts: &[&Alert], privacy: bool, now: DateTime<Utc>) -> Option<Notice> {
    let first = alerts.first()?;
    if privacy {
        return Some(Notice {
            title: "A limit runs out before it resets".into(),
            body: "Open Token Usage to see which one.".into(),
        });
    }
    let says = |alert: &Alert| match alert.kind {
        Kind::RunsOut(at) => format!(
            "{} runs out {}",
            subject_of(alert.provider, &alert.label),
            on_day(rounded(at, now), now)
        ),
        _ => format!("{} is used up", subject_of(alert.provider, &alert.label)),
    };
    let resets = when(first.resets_at, now);
    let (limit, credits) = allowance(&first.label);
    let mut body = match first.kind {
        Kind::RunsOut(_) if credits => {
            format!(
                "{} of its {limit} left. They reset {resets}.",
                percent(first.left)
            )
        }
        Kind::RunsOut(_) => format!(
            "{} left on its {limit}. It resets {resets}.",
            percent(first.left)
        ),
        _ => format!(
            "Its {limit} {} {resets}.",
            if credits { "reset" } else { "resets" }
        ),
    };
    for alert in &alerts[1..] {
        body.push_str(&format!(" {}.", says(alert)));
    }
    Some(Notice {
        title: says(first),
        body,
    })
}
fn returned(alerts: &[&Alert], privacy: bool) -> Option<Notice> {
    let first = alerts.first()?;
    if privacy {
        return Some(Notice {
            title: "A limit has reset".into(),
            body: "Open Token Usage to see which one.".into(),
        });
    }
    let mut tools = vec![];
    for alert in alerts {
        if !tools.contains(&alert.provider.account_name()) {
            tools.push(alert.provider.account_name());
        }
    }
    let many = tools.len() > 1;
    let mut tools = tools.into_iter().map(String::from).collect::<Vec<_>>();
    if alerts.len() == 1 {
        tools = vec![subject_of(first.provider, &first.label)];
    }
    Some(Notice {
        title: format!(
            "{} {} reset",
            names(tools.into_iter()),
            if many { "have" } else { "has" }
        ),
        body: if many || alerts.len() > 1 {
            "The limits you were warned about started over.".into()
        } else {
            format!("Its {} started over.", allowance(&first.label).0)
        },
    })
}
/// "weekly limit" or "monthly credits", and whether it is credits.
fn allowance(label: &str) -> (String, bool) {
    let name = lower_first(&limit_name(label));
    let credits = name.ends_with("credits");
    (
        if credits {
            name
        } else {
            format!("{name} limit")
        },
        credits,
    )
}

/// The tool, or "Claude Code's Fable limit" when a limit covers only some of its
/// models. The tool still works then, so it is not what is used up.
fn subject(provider: Provider, limit: Option<&LimitWindow>) -> String {
    subject_of(provider, limit.map_or("", |limit| &limit.label))
}
fn subject_of(provider: Provider, label: &str) -> String {
    let tool = provider.account_name();
    let part = match label.split_once(analytics::separator()) {
        Some(("Weekly" | "Monthly", scope)) | Some((scope, _)) => scope,
        None => match label {
            "Cursor models" => "own models",
            "Other models" => "other models",
            "Grok Bot weekly" => "Grok Bot",
            _ => return tool.into(),
        },
    };
    format!("{tool}'s {part} limit")
}
fn names(names: impl Iterator<Item = impl Into<String>>) -> String {
    let names = names.map(Into::into).collect::<Vec<String>>();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, rest @ ..] => format!("{one} and {} others", rest.len()),
    }
}
/// Where a person signs in to this tool.
pub fn sign_in(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "the Codex app or codex login",
        Provider::Claude => "Claude Code",
        Provider::Cursor => "Cursor",
        Provider::Kiro => "Kiro",
        Provider::Antigravity => "agy, its command-line tool",
        Provider::OpenCode => "OpenCode",
    }
}
/// "Weekly | Opus" to "Opus weekly", and "Gemini | weekly" to "Gemini weekly".
fn limit_name(label: &str) -> String {
    match label.split_once(analytics::separator()) {
        Some((kind @ ("Weekly" | "Monthly"), scope)) => format!("{scope} {}", lower_first(kind)),
        Some((scope, kind)) => format!("{scope} {kind}"),
        None => label.into(),
    }
}
/// Lowercases a plain first word. Names such as "Gemini" keep their capital.
fn lower_first(text: &str) -> String {
    if ["Weekly", "Monthly", "Session", "Trial", "Bonus"]
        .iter()
        .any(|word| text.starts_with(word))
    {
        text.to_lowercase()
    } else {
        text.into()
    }
}
fn day(at: DateTime<Utc>) -> chrono::NaiveDate {
    at.with_timezone(&Local).date_naive()
}
/// Days from today to that day on the calendar, in local time.
fn days(at: DateTime<Utc>, now: DateTime<Utc>) -> i64 {
    (day(at) - day(now)).num_days()
}
fn local(at: DateTime<Utc>, format: &str) -> String {
    at.with_timezone(&Local).format(format).to_string()
}
/// "Sun" within the next six days, "Dec 24" otherwise. The same weekday a week
/// from now is a date, so it cannot be read as today.
fn short_day(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    local(
        at,
        if (1..7).contains(&days(at, now)) {
            "%a"
        } else {
            "%b %-d"
        },
    )
}
/// "today 15:01", "Sun 08:20", or "Dec 24" past a week, in local time.
pub fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    if (0..7).contains(&days(at, now)) {
        exact(at, now)
    } else {
        short_day(at, now)
    }
}
/// [`when`], and the time however far off it is.
fn exact(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let day = if days(at, now) == 0 {
        "today".into()
    } else {
        short_day(at, now)
    };
    format!("{day} {}", local(at, "%H:%M"))
}
/// "today 15:01", "Sun" or "Dec 24".
fn day_or_time(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    if days(at, now) == 0 {
        exact(at, now)
    } else {
        short_day(at, now)
    }
}
/// "today at 15:01", "Sunday" or "on Dec 24", for the headline.
fn on_day(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match days(at, now) {
        0 => local(at, "today at %H:%M"),
        1..7 => local(at, "%A"),
        _ => local(at, "on %b %-d"),
    }
}
/// "today at 18:00", "tomorrow" or "in 6 days".
fn days_to(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match days(at, now) {
        ..=0 => local(at, "today at %H:%M"),
        1 => "tomorrow".into(),
        days => format!("in {days} days"),
    }
}
/// "Runs out Sat, resets Wed", with the times when both are on one day.
fn runs_out_and_resets(out: DateTime<Utc>, back: DateTime<Utc>, now: DateTime<Utc>) -> String {
    if day(out) == day(back) {
        format!(
            "Runs out {}, resets {}",
            exact(out, now),
            local(back, "%H:%M")
        )
    } else {
        format!(
            "Runs out {}, resets {}",
            day_or_time(out, now),
            day_or_time(back, now)
        )
    }
}
/// An estimate to ten minutes, once it is more than an hour off.
fn rounded(at: DateTime<Utc>, now: DateTime<Utc>) -> DateTime<Utc> {
    let step = 600;
    if at - now > Duration::hours(1) {
        DateTime::from_timestamp((at.timestamp() + step / 2) / step * step, 0).unwrap_or(at)
    } else {
        at
    }
}
/// [`when`] for an estimate.
pub fn about(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    when(rounded(at, now), now)
}
/// What to call a window of this length in a sentence.
fn period(minutes: Option<u64>) -> &'static str {
    match minutes.map(|minutes| minutes / 1440) {
        Some(1) => "day",
        Some(7) => "week",
        Some(28..=31) => "month",
        _ => "time",
    }
}
/// "3h 1m", "2d 4h", "12m".
pub fn span(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let minutes = (to - from).num_minutes().max(0);
    let (days, hours, mins) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}
/// Never rounds a little down to nothing, or nearly full up to full.
pub fn percent(value: f64) -> String {
    if value > 0. && value < 1. {
        "<1%".into()
    } else if value > 99. && value < 100. {
        "99%".into()
    } else {
        format!("{value:.0}%")
    }
}
fn rate(value: f64) -> String {
    if value < 10. {
        format!("{value:.1}%")
    } else {
        format!("{value:.0}%")
    }
}
fn amount(value: f64) -> String {
    if value >= 100. || value.fract() < 0.05 {
        super::views::grouped(value.round() as usize)
    } else {
        format!("{value:.1}")
    }
}
/// What can be used until the reset, and what was used so far: "5.6% a day", or
/// "about 35 a day" for credits. Under a day of either is not stretched to one.
fn pace(limit: &LimitWindow, now: DateTime<Utc>) -> Option<(String, String)> {
    let reset = limit.resets_at?;
    let start = reset - Duration::minutes(i64::try_from(limit.duration_minutes?).ok()?);
    let words = |percent: f64, from: DateTime<Utc>, to: DateTime<Utc>| {
        let days = (to - from).num_seconds() as f64 / 86400.;
        let share = |value: f64| match &limit.credits {
            Some(credits) => {
                let count = value / 100. * credits.limit;
                amount(if count < 10. { count } else { count.round() })
            }
            None => rate(value),
        };
        if days <= 0. || percent <= 0. {
            None
        } else if days < 1. {
            Some(format!("{} in {}", share(percent), span(from, to)))
        } else if limit.credits.is_some() {
            Some(format!("About {} a day", share(percent / days)))
        } else {
            Some(format!("{} a day", share(percent / days)))
        }
    };
    Some((
        words(limit.remaining(), now, reset)?,
        words(limit.used_percent, start, now).unwrap_or_else(|| "Nothing yet".into()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use token_usage::model::CreditBalance;

    /// Noon local time on a Saturday, so "today" and weekday names are stable.
    fn noon() -> DateTime<Utc> {
        Local
            .with_ymd_and_hms(2026, 12, 5, 12, 0, 0)
            .unwrap()
            .with_timezone(&Utc)
    }
    fn window(label: &str, left: f64, hours: f64, minutes: u64) -> LimitWindow {
        LimitWindow {
            label: label.into(),
            used_percent: 100. - left,
            resets_at: Some(noon() + Duration::seconds((hours * 3600.) as i64)),
            duration_minutes: Some(minutes),
            credits: None,
        }
    }
    fn row(provider: Provider, limits: Vec<LimitWindow>) -> LimitRow {
        let mut status = ProviderStatus::empty(provider);
        status.limits = limits;
        status.checked_at = Some(noon());
        status.stale = false;
        LimitRow::new(&status, &Config::default(), "Pro".into(), false, noon())
    }
    fn weekly(provider: Provider, left: f64) -> LimitRow {
        row(provider, vec![window("Weekly", left, 108., 10080)])
    }

    #[test]
    fn the_headline_names_what_runs_out_and_who_has_room() {
        let rows = [
            weekly(Provider::Claude, 25.),
            weekly(Provider::Cursor, 92.),
            weekly(Provider::Codex, 78.),
        ];
        assert_eq!(
            rows[0].out_at().map(|at| (at - noon()).num_hours()),
            Some(20)
        );
        assert_eq!(
            headline(&rows, noon()),
            (
                "Claude Code runs out Sunday".into(),
                "Cursor has the most room, 92% left.".into()
            )
        );
        assert_eq!(rows[0].says(noon(), false), "Runs out Sun, resets Thu");
        assert_eq!(rows[0].says(noon(), true), "Runs out Sun");
        assert_eq!(rows[0].terms(), "Pro, weekly");
    }

    #[test]
    fn the_first_to_run_out_leads_and_the_others_follow() {
        let mut rows = vec![weekly(Provider::Claude, 25.), weekly(Provider::Kiro, 30.)];
        assert_eq!(
            headline(&rows, noon()),
            (
                "Claude Code runs out Sunday".into(),
                "Kiro runs out Sunday.".into()
            )
        );
        rows.push(weekly(Provider::Codex, 40.));
        assert_eq!(
            headline(&rows, noon()).1,
            "Kiro and ChatGPT also run out early."
        );
    }

    #[test]
    fn running_out_today_says_the_time() {
        let rows = [weekly(Provider::Claude, 3.), weekly(Provider::Cursor, 92.)];
        let (title, note) = headline(&rows, noon());
        assert!(
            title.starts_with("Claude Code runs out today at 13:"),
            "{title}"
        );
        assert_eq!(
            note,
            "It resets Thu 00:00. Cursor has the most room, 92% left."
        );
    }

    #[test]
    fn a_spent_allowance_is_used_up_and_not_about_to_run_out() {
        let rows = [weekly(Provider::Claude, 0.), weekly(Provider::Codex, 78.)];
        let (title, note) = headline(&rows, noon());
        assert_eq!(title, "Claude Code is used up");
        assert_eq!(
            note,
            "It resets Thu 00:00. ChatGPT has the most room, 78% left."
        );
        assert_eq!(rows[0].says(noon(), false), "Used up, resets Thu");
        assert_eq!(rows[0].group(noon()), Group::Early);
    }

    #[test]
    fn a_limit_on_some_models_is_not_the_whole_tool() {
        let title = |provider, limits| headline(&[row(provider, limits)], noon()).0;
        let fable = window("Weekly | Fable", 0., 108., 10080);
        let week = window("Weekly", 60., 108., 10080);
        assert_eq!(
            title(Provider::Claude, vec![week.clone(), fable]),
            "Claude Code's Fable limit is used up"
        );
        // Once the whole week is gone too, the tool is.
        let gone = window("Weekly", 0., 108., 10080);
        let both = vec![gone, window("Weekly | Fable", 0., 108., 10080)];
        assert_eq!(title(Provider::Claude, both), "Claude Code is used up");
        let pools = vec![
            window("Monthly", 60., 300., 43200),
            window("Other models", 0., 300., 43200),
        ];
        assert_eq!(
            title(Provider::Cursor, pools),
            "Cursor's other models limit is used up"
        );
        let gemini = vec![
            window("Gemini | 5-hour", 0., 2., 300),
            window("Gemini | weekly", 80., 108., 10080),
            window("Claude / GPT | weekly", 90., 108., 10080),
        ];
        assert_eq!(
            title(Provider::Antigravity, gemini),
            "Antigravity's Gemini limit is used up until 14:00"
        );
    }

    #[test]
    fn a_used_up_session_pauses_a_tool_whose_week_still_lasts() {
        let rows = [row(
            Provider::Claude,
            vec![
                window("5-hour session", 0., 2., 300),
                window("Weekly", 80., 108., 10080),
            ],
        )];
        assert_eq!(
            headline(&rows, noon()).0,
            "Claude Code is paused until 14:00"
        );
        // A paused tool is never offered as the one with room.
        assert!(!headline(&rows, noon()).1.contains("most room"));
    }

    #[test]
    fn nothing_wrong_says_so() {
        assert_eq!(
            headline(&[weekly(Provider::Cursor, 92.)], noon()).0,
            "Everything lasts until it resets"
        );
        assert_eq!(headline(&[], noon()).0, "No limits to show yet");
    }

    #[test]
    fn a_missing_limit_says_what_to_do() {
        let state = |change: fn(&mut ProviderStatus, &mut Config)| {
            let mut status = ProviderStatus::empty(Provider::Cursor);
            let mut config = Config::default();
            change(&mut status, &mut config);
            LimitRow::new(&status, &config, String::new(), false, noon())
        };
        let signed_out = state(|status, _| status.detail = "Sign in to Cursor CLI".into());
        assert_eq!(
            signed_out.says(noon(), false),
            "Signed out. Sign in with Cursor."
        );
        assert_eq!(signed_out.group(noon()), Group::Needs);
        for detail in [
            "Cursor could not be reached.",
            // These accounts are signed in; their answer had no limits to show.
            "This ChatGPT account did not report subscription limits",
            "OpenCode did not report all Go usage windows",
            "Cursor's weekly allowance is unavailable. Previous results are retained.",
        ] {
            let mut status = ProviderStatus::empty(Provider::Cursor);
            status.detail = detail.into();
            let row = LimitRow::new(&status, &Config::default(), String::new(), false, noon());
            assert_eq!(row.state(noon()), State::Gap(Gap::Failed), "{detail}");
        }
        let old = state(|status, _| {
            status.detail = "Update the Codex command-line tool to read its limits.".into()
        });
        assert_eq!(old.state(noon()), State::Gap(Gap::Tool));
        let offline = state(|_, config| config.online = false);
        assert_eq!(offline.state(noon()), State::Gap(Gap::Offline));
        let none = state(|status, _| {
            status.checked_at = Some(noon());
            status.stale = false;
        });
        assert_eq!(none.says(noon(), false), "No limit reported");
        assert_eq!(none.group(noon()), Group::Free);
        // Without a Go key OpenCode is never asked, which is no fault to warn about.
        let opencode = |key: Option<&str>| {
            let mut status = ProviderStatus::empty(Provider::OpenCode);
            status.checked_at = Some(noon());
            status.stale = false;
            status.account_fingerprint = key.map(Into::into);
            LimitRow::new(&status, &Config::default(), String::new(), false, noon())
        };
        let no_key = opencode(None);
        assert_eq!(
            no_key.says(noon(), false),
            "No Go key. Connect OpenCode Go to see limits."
        );
        assert!(!no_key.alarm(noon()));
        assert_eq!(
            opencode(Some("key")).state(noon()),
            State::Gap(Gap::NoLimit)
        );
    }

    /// A week that started two hours ago, with 11% used.
    fn just_started(provider: Provider) -> LimitRow {
        row(provider, vec![window("Weekly", 89., 166., 10080)])
    }
    fn listed(facts: &[Fact]) -> Vec<(&str, &str)> {
        facts
            .iter()
            .map(|fact| (fact.name.as_str(), fact.value.as_str()))
            .collect()
    }

    #[test]
    fn a_week_that_just_started_gets_no_warning_and_no_promise() {
        let fresh = just_started(Provider::Codex);
        assert_eq!(fresh.out_at(), None);
        assert!(!fresh.alarm(noon()));
        assert_eq!(fresh.group(noon()), Group::Room);
        for short in [true, false] {
            assert_eq!(fresh.says(noon(), short), "Resets in 7 days");
        }
        assert_eq!(
            listed(&fresh.details(noon())),
            [
                ("Dotted line, time left", "99% of the week"),
                // The same weekday as today, so it is a date.
                ("Resets", "Dec 12 10:00"),
                ("Will it last?", "Too early to tell"),
            ]
        );
        // Alone, beside one that lasts, and beside one that runs out.
        assert_eq!(
            headline(&[just_started(Provider::Codex)], noon()),
            (
                "Too early to tell what will last".into(),
                "ChatGPT has the most room, 89% left.".into()
            )
        );
        let mixed = [fresh.clone(), weekly(Provider::Kiro, 70.)];
        assert_eq!(
            headline(&mixed, noon()),
            (
                "Nothing is on track to run out".into(),
                "It is too early to tell for ChatGPT. ChatGPT has the most room, 89% left.".into()
            )
        );
        let warned = [weekly(Provider::Claude, 25.), fresh];
        assert_eq!(
            headline(&warned, noon()),
            (
                "Claude Code runs out Sunday".into(),
                "ChatGPT has the most room, 89% left.".into()
            )
        );
    }

    #[test]
    fn a_close_call_is_calm() {
        // 52% used at the middle of a week runs out 6 hours before the reset.
        let close = row(Provider::Kiro, vec![window("Weekly", 48., 84., 10080)]);
        assert_eq!(
            close.says(noon(), false),
            "Might just last, resets in 4 days"
        );
        assert_eq!(close.says(noon(), true), "Might just last");
        assert!(!close.alarm(noon()));
        assert_eq!(close.out_at(), None);
        assert_eq!(close.group(noon()), Group::Room);
        assert_eq!(
            listed(&close.details(noon())),
            [
                ("Dotted line, time left", "50% of the week"),
                ("Might run out", "About Tue 17:30"),
                ("Resets", "Wed 00:00"),
                ("To last until the reset", "14% a day"),
                ("Used so far", "15% a day"),
            ]
        );
        // It leads only when nothing really runs out, and is never the roomiest.
        assert_eq!(
            headline(std::slice::from_ref(&close), noon()),
            ("Kiro might just last".into(), String::new())
        );
        let fresh = just_started(Provider::Codex);
        assert_eq!(
            headline(&[close.clone(), fresh], noon()),
            (
                "Kiro might just last".into(),
                "It is too early to tell for ChatGPT. ChatGPT has the most room, 89% left.".into()
            )
        );
        let warned = [
            weekly(Provider::Claude, 25.),
            close,
            weekly(Provider::Cursor, 92.),
        ];
        assert_eq!(
            headline(&warned, noon()),
            (
                "Claude Code runs out Sunday".into(),
                "Cursor has the most room, 92% left.".into()
            )
        );
    }

    #[test]
    fn heavy_use_at_the_start_still_warns() {
        let row = row(
            Provider::Claude,
            vec![window("Weekly", 45., 160., 10080)], // 55% in 8 hours
        );
        assert!(row.alarm(noon()));
        assert_eq!(row.group(noon()), Group::Early);
        let title = headline(std::slice::from_ref(&row), noon()).0;
        assert!(
            title.starts_with("Claude Code runs out today at 18:"),
            "{title}"
        );
        // Eight hours are not stretched to a daily rate of 165%.
        let details = row.details(noon());
        assert!(listed(&details).contains(&("Used so far", "55% in 8h 0m")));
        assert!(listed(&details).contains(&("Runs out", "About 18:30 today")));
    }

    #[test]
    fn a_limit_without_a_window_length_is_not_said_to_last() {
        let mut trial = window("Trial credits", 60., 200., 10080);
        trial.duration_minutes = None;
        let rows = [row(Provider::Kiro, vec![trial])];
        assert_eq!(rows[0].says(noon(), false), "Resets in 8 days");
        assert_eq!(headline(&rows, noon()).0, "Nothing is on track to run out");
        assert_eq!(
            listed(&rows[0].details(noon())),
            [("Resets", "Dec 13 20:00")]
        );
    }

    #[test]
    fn the_phrase_names_days_and_adds_times_when_they_are_needed() {
        let says = |left, hours| {
            row(Provider::Codex, vec![window("Weekly", left, hours, 10080)]).says(noon(), false)
        };
        assert_eq!(says(92., 108.), "Lasts until it resets in 5 days");
        assert_eq!(says(92., 20.), "Lasts until it resets tomorrow");
        assert_eq!(says(92., 6.), "Lasts until it resets today at 18:00");
        assert_eq!(says(3., 108.), "Runs out today 13:50, resets Thu");
        // Out and back on one day.
        assert_eq!(says(2., 8.), "Runs out today 15:20, resets 20:00");
        assert_eq!(says(12., 34.), "Runs out Sun 06:20, resets 22:00");
        assert_eq!(says(0., 6.), "Used up, resets today 18:00");
        assert_eq!(
            weekly(Provider::Codex, 92.).says(noon(), true),
            "Lasts, resets in 5 days"
        );
    }

    #[test]
    fn the_details_say_what_the_line_is_and_the_daily_pace() {
        assert_eq!(
            listed(&weekly(Provider::Claude, 25.).details(noon())),
            [
                ("Dotted line, time left", "64% of the week"),
                ("Runs out", "About Sun 08:00"),
                ("Resets", "Thu 00:00"),
                ("To last until the reset", "5.6% a day"),
                ("Used so far", "30% a day"),
            ]
        );
        // Used up: the line has nothing left to be compared with.
        assert_eq!(
            listed(&weekly(Provider::Claude, 0.).details(noon())),
            [("Resets", "Thu 00:00")]
        );
        assert!(
            listed(&weekly(Provider::Claude, 100.).details(noon()))
                .contains(&("Used so far", "Nothing yet"))
        );
    }

    #[test]
    fn credits_are_counted_in_credits() {
        let mut credits = window("Monthly credits", 21., 134., 43200);
        credits.credits = Some(CreditBalance {
            used: 790.,
            limit: 1000.,
        });
        assert_eq!(
            listed(&row(Provider::Kiro, vec![credits]).details(noon())),
            [
                ("Dotted line, time left", "19% of the month"),
                ("Credits left", "210 of 1,000"),
                ("Resets", "Fri 02:00"),
                ("To last until the reset", "About 38 a day"),
                ("Used so far", "About 32 a day"),
            ]
        );
    }

    #[test]
    fn the_line_and_the_warning_agree_once_the_window_is_under_way() {
        // A fill that stops short of the dotted line is the one that runs out.
        for hours in (1..=151).step_by(5) {
            for left in 1..=99 {
                let row = row(
                    Provider::Claude,
                    vec![window("Weekly", f64::from(left), f64::from(hours), 10080)],
                );
                let line = row.time_left(noon()).unwrap();
                if (line - f64::from(left)).abs() > 0.01 {
                    assert_eq!(
                        matches!(row.state(noon()), State::Runs { .. } | State::Close { .. }),
                        f64::from(left) < line,
                        "{left}% left, {hours} hours to go"
                    );
                }
            }
        }
    }

    #[test]
    fn credits_and_other_windows_are_listed() {
        let mut credits = window("Monthly credits", 12., 460., 43200);
        credits.credits = Some(CreditBalance {
            used: 880.,
            limit: 1000.,
        });
        let kiro = row(Provider::Kiro, vec![credits]);
        assert_eq!(kiro.terms(), "Pro, monthly");
        assert!(
            kiro.facts(noon())
                .iter()
                .any(|fact| fact.value == "120 of 1,000")
        );
        let label = format!("Weekly{}Opus", analytics::separator());
        let claude = row(
            Provider::Claude,
            vec![
                window("Weekly", 25., 108., 10080),
                window(&label, 48., 108., 10080),
            ],
        );
        assert!(
            claude
                .facts(noon())
                .iter()
                .any(|fact| fact.name == "Opus weekly")
        );
    }

    #[test]
    fn a_passed_reset_reads_as_full_until_the_next_check() {
        let row = row(Provider::Codex, vec![window("Weekly", 20., -1., 10080)]);
        assert_eq!(row.left(noon()), Some(100.));
        assert_eq!(row.says(noon(), true), "Just reset");
        assert_eq!(row.time_left(noon()), None);
    }

    #[test]
    fn tools_that_run_out_come_first() {
        let mut rows = vec![
            weekly(Provider::Cursor, 92.),
            weekly(Provider::Codex, 78.),
            weekly(Provider::Kiro, 30.),
            weekly(Provider::Claude, 25.),
        ];
        sort(&mut rows, noon());
        assert_eq!(
            rows.iter().map(|row| row.provider).collect::<Vec<_>>(),
            [
                Provider::Claude,
                Provider::Kiro,
                Provider::Codex,
                Provider::Cursor
            ]
        );
    }

    #[test]
    fn spans_and_percents_read_short() {
        let now = noon();
        assert_eq!(span(now, now + Duration::minutes(181)), "3h 1m");
        assert_eq!(span(now, now + Duration::hours(52)), "2d 4h");
        assert_eq!(span(now, now - Duration::hours(1)), "0m");
        assert_eq!(percent(0.4), "<1%");
        assert_eq!(percent(99.7), "99%");
        assert_eq!(percent(0.), "0%");
        assert_eq!(when(now + Duration::days(19), now), "Dec 24");
        assert_eq!(when(now + Duration::days(6), now), "Fri 12:00");
        // A week from now is the same weekday as today.
        assert_eq!(when(now + Duration::hours(160), now), "Dec 12");
    }

    fn alert(provider: Provider, label: &str, kind: Kind, left: f64) -> Alert {
        Alert {
            provider,
            label: label.into(),
            kind,
            left,
            resets_at: noon() + Duration::hours(108),
        }
    }
    fn notice(title: &str, body: &str) -> Notice {
        Notice {
            title: title.into(),
            body: body.into(),
        }
    }

    #[test]
    fn a_notification_says_what_runs_out_and_when_it_is_back() {
        let sunday = Kind::RunsOut(noon() + Duration::hours(20));
        let say = |alerts: &[Alert]| notices(alerts, false, noon());
        assert_eq!(
            say(&[alert(Provider::Claude, "Weekly", sunday, 25.)]),
            [notice(
                "Claude Code runs out Sunday",
                "25% left on its weekly limit. It resets Thu 00:00."
            )]
        );
        assert_eq!(
            say(&[alert(Provider::Kiro, "Monthly credits", sunday, 12.)]),
            [notice(
                "Kiro runs out Sunday",
                "12% of its monthly credits left. They reset Thu 00:00."
            )]
        );
        assert_eq!(
            say(&[alert(Provider::Claude, "Weekly | Opus", Kind::Spent, 0.)]),
            [notice(
                "Claude Code's Opus limit is used up",
                "Its Opus weekly limit resets Thu 00:00."
            )]
        );
        assert_eq!(
            say(&[alert(Provider::Claude, "Weekly", Kind::Reset, 100.)]),
            [notice(
                "Claude Code has reset",
                "Its weekly limit started over."
            )]
        );
        assert!(say(&[]).is_empty());
    }

    #[test]
    fn several_alerts_share_a_notification() {
        let today = Kind::RunsOut(noon() + Duration::minutes(200));
        let sunday = Kind::RunsOut(noon() + Duration::hours(20));
        let say = |alerts: &[Alert]| notices(alerts, false, noon());
        assert_eq!(
            say(&[
                alert(Provider::Kiro, "Monthly credits", sunday, 12.),
                alert(Provider::Claude, "Weekly", today, 6.),
            ]),
            [notice(
                "Claude Code runs out today at 15:20",
                "6% left on its weekly limit. It resets Thu 00:00. Kiro runs out Sunday."
            )]
        );
        let two = say(&[
            alert(Provider::Claude, "Weekly", Kind::Reset, 100.),
            alert(Provider::Codex, "Weekly", Kind::Reset, 100.),
            alert(Provider::Kiro, "Monthly credits", sunday, 12.),
        ]);
        assert_eq!(two.len(), 2);
        assert_eq!(two[1].title, "Claude Code and ChatGPT have reset");
        // Two limits of one tool are still one tool.
        let one = say(&[
            alert(Provider::Claude, "Weekly", Kind::Reset, 100.),
            alert(Provider::Claude, "Weekly | Opus", Kind::Reset, 100.),
        ]);
        assert_eq!(one[0].title, "Claude Code has reset");
    }

    #[test]
    fn privacy_keeps_names_and_figures_out_of_notifications() {
        let alerts = [
            alert(Provider::Claude, "Weekly", Kind::Spent, 0.),
            alert(Provider::Kiro, "Monthly credits", Kind::Reset, 100.),
        ];
        let said = notices(&alerts, true, noon());
        assert_eq!(said.len(), 2);
        for text in said.iter().flat_map(|notice| [&notice.title, &notice.body]) {
            assert!(!text.contains("Claude") && !text.contains("Kiro"), "{text}");
            assert!(
                !text.chars().any(|letter| letter.is_ascii_digit()),
                "{text}"
            );
        }
    }
}
