//! What to say about each tool's allowance: the headline, the state of a band
//! and the facts inside an open one. Words only, no drawing, so all of it is
//! tested here.
use chrono::{DateTime, Duration, Local, Utc};
use token_usage::{
    analytics,
    config::Config,
    model::{LimitWindow, Provider, ProviderStatus},
    runway,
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
    pub out_at: Option<DateTime<Utc>>,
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
    /// The tool only answers while it is open.
    Closed,
    /// The login is there but its own app has to renew it.
    Expired,
    /// The check failed for another reason; it is tried again on refresh.
    Failed,
    /// The tool answered and has no limit.
    NoLimit,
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
    Lasts {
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
        let out_at = main.as_ref().and_then(|limit| runway::runs_out(limit, now));
        let gap = main.is_none().then(|| {
            let detail = status.detail.to_lowercase();
            if !config.online {
                Gap::Offline
            } else if status.checked_at.is_some() && !status.stale {
                Gap::NoLimit
            } else if checking {
                Gap::Checking
            } else if detail.contains("is closed") {
                Gap::Closed
            } else if detail.contains("login has expired") {
                Gap::Expired
            } else if detail.contains("could not") || detail.contains("returned") {
                Gap::Failed
            } else {
                Gap::SignIn
            }
        });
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
            out_at,
            old,
            gap,
        }
    }
    pub fn name(&self) -> &'static str {
        self.provider.account_name()
    }
    pub fn state(&self, now: DateTime<Utc>) -> State {
        let Some(limit) = &self.main else {
            return State::Gap(self.gap.unwrap_or(Gap::NoLimit));
        };
        match (limit.resets_at, self.out_at) {
            (Some(reset), _) if reset <= now => State::Reset,
            (Some(back), Some(_)) if limit.remaining() <= 0. => State::Spent { back },
            (Some(back), Some(out)) => State::Runs { out, back },
            (Some(reset), None) => State::Lasts { reset },
            (None, _) => State::NoDate,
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
    /// What would be left at a pace that uses the allowance up exactly at the reset.
    pub fn even(&self, now: DateTime<Utc>) -> Option<f64> {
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
    /// The words on the band. `short` is for the quick view.
    pub fn says(&self, now: DateTime<Utc>, short: bool) -> String {
        match self.state(now) {
            State::Spent { .. } => "Used up".into(),
            State::Runs { out, .. } if short => format!("Out {}", about(out, now)),
            State::Runs { out, .. } => format!("Runs out {}", about(out, now)),
            State::Lasts { reset } => format!("Resets {}", when(reset, now)),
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
                (Gap::Closed, true) => "Not open".into(),
                (Gap::Closed, false) => {
                    format!("Open {} to see its limits, then refresh.", self.name())
                }
                (Gap::Expired, true) => "Login expired".into(),
                (Gap::Expired, false) => {
                    format!(
                        "Login expired. Open {} to renew it, then refresh.",
                        self.name()
                    )
                }
                (Gap::Failed, true) => "Not checked".into(),
                (Gap::Failed, false) => "The check failed. Refresh to try again.".into(),
                (Gap::NoLimit, true) => "No limit".into(),
                (Gap::NoLimit, false) => "No limit reported".into(),
            },
        }
    }
    /// "Back Thu 00:34" for an allowance that will be gone before it resets.
    pub fn back(&self, now: DateTime<Utc>) -> Option<String> {
        match self.state(now) {
            State::Spent { back } | State::Runs { back, .. } => {
                Some(format!("Back {}", when(back, now)))
            }
            _ => None,
        }
    }
    pub fn group(&self, now: DateTime<Utc>) -> Group {
        match self.state(now) {
            State::Spent { .. } | State::Runs { .. } => Group::Early,
            State::Gap(Gap::SignIn | Gap::Closed | Gap::Expired | Gap::Failed | Gap::Offline) => {
                Group::Needs
            }
            State::Gap(Gap::NoLimit) => Group::Free,
            _ => Group::Room,
        }
    }
    /// A state that wants attention, drawn with a warning mark.
    pub fn alarm(&self, now: DateTime<Utc>) -> bool {
        matches!(
            self.state(now),
            State::Spent { .. }
                | State::Runs { .. }
                | State::Gap(Gap::SignIn | Gap::Closed | Gap::Expired | Gap::Failed)
        )
    }
    /// The numbers inside an open band.
    pub fn facts(&self, now: DateTime<Utc>) -> Vec<Fact> {
        let mut facts = vec![];
        if let Some(limit) = self.main.as_ref().filter(|limit| !limit.expired(now)) {
            facts.push(match self.even(now) {
                Some(even) => fact(
                    "Used so far",
                    percent(limit.used_percent.clamp(0., 100.)),
                    format!("An even pace would be {}", percent(100. - even)),
                ),
                None => fact(
                    "Used so far",
                    percent(limit.used_percent.clamp(0., 100.)),
                    "",
                ),
            });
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
            match (self.state(now), daily(limit, now)) {
                (State::Runs { .. }, Some((can, been))) => facts.push(fact(
                    "To last until the reset",
                    format!("{} a day", rate(can)),
                    format!("You have used {} a day", rate(been)),
                )),
                (State::Lasts { reset }, _) => facts.push(fact(
                    "Resets",
                    when(reset, now),
                    format!("In {}", span(now, reset)),
                )),
                (State::Spent { back }, _) => facts.push(fact(
                    "Back",
                    when(back, now),
                    format!("In {}", span(now, back)),
                )),
                _ => {}
            }
        }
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Early,
    Needs,
    Room,
    /// Tools that report usage but no limit.
    Free,
}
impl Group {
    pub const ALL: [Self; 4] = [Self::Early, Self::Needs, Self::Room, Self::Free];
    pub fn title(self) -> &'static str {
        match self {
            Self::Early => "Runs out before it resets",
            Self::Needs => "Needs you",
            Self::Room => "Room to spare",
            Self::Free => "Without a limit",
        }
    }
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
        let group = Group::ALL
            .iter()
            .position(|group| *group == row.group(now))
            .unwrap_or(0);
        (
            group,
            row.out_at.map_or(i64::MAX, |at| at.timestamp()),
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
            State::Runs { out, back } => early.push((row, out, back)),
            _ => {}
        }
    }
    spent.sort_by_key(|(_, back)| *back);
    early.sort_by_key(|(_, out, _)| *out);
    let room = rows
        .iter()
        .filter(|row| {
            matches!(row.state(now), State::Lasts { .. } | State::Reset)
                && row.paused(now).is_none()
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
            notes.push(format!("It is back {}.", when(*back, now)));
            format!("{} is used up", row.name())
        } else {
            notes.push(format!(
                "{} is back first, {}.",
                row.name(),
                when(*back, now)
            ));
            format!(
                "{} are used up",
                names(spent.iter().map(|(row, _)| row.name()))
            )
        }
    } else if let Some((row, back)) = paused {
        notes.push("Its short limit is used up. The longer one is not.".into());
        format!(
            "{} is paused until {}",
            row.name(),
            when(back, now).replace("today ", "")
        )
    } else if let Some((row, out, back)) = early.first().copied() {
        if day(out) == day(now) {
            notes.push(format!("It is back {}.", when(back, now)));
            early.remove(0);
            format!(
                "{} runs out {}",
                row.name(),
                about(out, now).replace("today ", "today at ")
            )
        } else {
            let title = format!(
                "{} {} out early",
                names(early.iter().map(|(row, _, _)| row.name())),
                if early.len() == 1 { "runs" } else { "run" }
            );
            let lasts = early
                .iter()
                .enumerate()
                .map(|(index, (row, out, _))| {
                    format!(
                        "{}{} until {}",
                        row.name(),
                        if index == 0 { " lasts" } else { "" },
                        about(*out, now)
                    )
                })
                .take(2)
                .collect::<Vec<_>>();
            notes.push(format!("{}.", lasts.join(", ")));
            early.clear();
            title
        }
    } else if rows
        .iter()
        .any(|row| matches!(row.state(now), State::Lasts { .. } | State::Reset))
    {
        "Everything lasts until it resets".into()
    } else if rows.iter().any(|row| row.main.is_some()) {
        "Nothing is about to run out".into()
    } else {
        "No limits to show yet".into()
    };
    if let Some((row, out, _)) = early.first() {
        notes.push(format!("{} lasts until {}.", row.name(), about(*out, now)));
    }
    notes.extend(room);
    (title, notes.join(" "))
}

fn names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names = names.collect::<Vec<_>>();
    match names.as_slice() {
        [] => String::new(),
        [one] => (*one).into(),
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
        Provider::Antigravity => "Antigravity",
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
/// "today 15:01", "Sun 08:20", or "Dec 24" past a week, in local time.
pub fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    if day(at) == day(now) {
        local.format("today %H:%M").to_string()
    } else if at - now < Duration::days(7) && at > now {
        local.format("%a %H:%M").to_string()
    } else {
        local.format("%b %-d").to_string()
    }
}
/// [`when`] for an estimate: to ten minutes, once it is more than an hour off.
pub fn about(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let step = 600;
    let at = if at - now > Duration::hours(1) {
        DateTime::from_timestamp((at.timestamp() + step / 2) / step * step, 0).unwrap_or(at)
    } else {
        at
    };
    when(at, now)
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
/// Percent a day that would last until the reset, and percent a day used so far.
fn daily(limit: &LimitWindow, now: DateTime<Utc>) -> Option<(f64, f64)> {
    let (reset, minutes) = (limit.resets_at?, limit.duration_minutes?);
    let ahead = (reset - now).num_seconds() as f64 / 86400.;
    let gone = minutes as f64 / 1440. - ahead;
    (ahead > 0. && gone > 0.).then(|| (limit.remaining() / ahead, limit.used_percent / gone))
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
        assert_eq!(rows[0].out_at.map(|at| (at - noon()).num_hours()), Some(20));
        assert_eq!(
            headline(&rows, noon()),
            (
                "Claude Code runs out early".into(),
                "Claude Code lasts until Sun 08:00. Cursor has the most room, 92% left.".into()
            )
        );
        assert_eq!(rows[0].says(noon(), false), "Runs out Sun 08:00");
        assert_eq!(rows[0].back(noon()).as_deref(), Some("Back Thu 00:00"));
        assert_eq!(rows[0].terms(), "Pro, weekly");
    }

    #[test]
    fn two_tools_share_the_headline_and_more_are_counted() {
        let mut rows = vec![weekly(Provider::Claude, 25.), weekly(Provider::Kiro, 30.)];
        let (title, note) = headline(&rows, noon());
        assert_eq!(title, "Claude Code and Kiro run out early");
        assert_eq!(
            note,
            "Claude Code lasts until Sun 08:00, Kiro until Sun 13:40."
        );
        rows.push(weekly(Provider::Codex, 40.));
        assert_eq!(
            headline(&rows, noon()).0,
            "Claude Code and 2 others run out early"
        );
    }

    #[test]
    fn running_out_today_says_the_time_and_the_way_back() {
        let rows = [weekly(Provider::Claude, 3.), weekly(Provider::Cursor, 92.)];
        let (title, note) = headline(&rows, noon());
        assert!(
            title.starts_with("Claude Code runs out today at 13:"),
            "{title}"
        );
        assert_eq!(
            note,
            "It is back Thu 00:00. Cursor has the most room, 92% left."
        );
    }

    #[test]
    fn a_spent_allowance_is_used_up_and_not_about_to_run_out() {
        let rows = [weekly(Provider::Claude, 0.), weekly(Provider::Codex, 78.)];
        let (title, note) = headline(&rows, noon());
        assert_eq!(title, "Claude Code is used up");
        assert_eq!(
            note,
            "It is back Thu 00:00. ChatGPT has the most room, 78% left."
        );
        assert_eq!(rows[0].says(noon(), false), "Used up");
        assert_eq!(rows[0].group(noon()), Group::Early);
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
        let failed = state(|status, _| status.detail = "Cursor could not be reached.".into());
        assert_eq!(failed.state(noon()), State::Gap(Gap::Failed));
        let expired = state(|status, _| {
            status.detail =
                "Claude Code login has expired. Open Claude Code to renew it, then refresh.".into()
        });
        assert_eq!(expired.state(noon()), State::Gap(Gap::Expired));
        let closed = state(|status, _| {
            status.detail =
                "Antigravity is closed. Open it, then refresh to read its limits.".into()
        });
        assert_eq!(closed.state(noon()), State::Gap(Gap::Closed));
        let offline = state(|_, config| config.online = false);
        assert_eq!(offline.state(noon()), State::Gap(Gap::Offline));
        let none = state(|status, _| {
            status.checked_at = Some(noon());
            status.stale = false;
        });
        assert_eq!(none.says(noon(), false), "No limit reported");
        assert_eq!(none.group(noon()), Group::Free);
    }

    #[test]
    fn an_open_band_says_the_daily_pace_that_lasts() {
        let facts = weekly(Provider::Claude, 25.).facts(noon());
        assert_eq!(facts[0].value, "75%");
        assert_eq!(facts[0].note, "An even pace would be 36%");
        assert_eq!(facts[1].name, "To last until the reset");
        assert_eq!(facts[1].value, "5.6% a day");
        assert_eq!(facts[1].note, "You have used 30% a day");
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
        assert_eq!(row.even(noon()), None);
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
    }
}
