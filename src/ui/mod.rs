mod activity;
mod charts;
mod columns;
mod controls;
mod derived;
mod layout;
mod notify;
mod outlook;
mod pocket;
mod settings;
mod table;
mod theme;
mod timing;
mod tray;
mod usage;
mod views;
mod window;

#[cfg(target_os = "linux")]
use window::APP_NAME;
#[cfg(any(windows, target_os = "linux"))]
pub(crate) use window::claim_single_instance;
#[cfg(windows)]
pub(crate) use window::follow_screens;
pub(crate) use window::{opening_place, window_title};

use chrono::Utc;
use gpui::{div, prelude::*, px, rgb, *};
use gpui_component::input::{InputEvent, InputState};
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant, SystemTime},
};
use table::{Column, CostFilter, Sort, Table};
use theme::*;
use token_usage::{
    analytics::{self, Period},
    config::Config,
    connections::Connections,
    model::{Provider, Snapshot},
    providers,
    store::Store,
};
use usage::{Group, Mode};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Usage,
    Activity,
    Settings,
}
impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Usage => "Usage",
            Self::Activity => "Activity",
            Self::Settings => "Settings",
        }
    }
}
#[derive(Clone)]
enum UiAction {
    Noop,
    Page(Page),
    Period(Period),
    Provider(Option<Provider>),
    Sort(Table, Column),
    ResetSort(Table),
    CostFilter(Table, CostFilter),
    ClearFilters(Table),
    Refresh,
    Export,
    Privacy,
    Online,
    Alerts,
    /// Opens the app when the person signs in to the computer.
    Startup,
    Dark,
    SetDark(bool),
    Compact,
    Quit,
    Mode(Mode),
    Group(Group),
    /// Opens a band in place, or closes it.
    Open(Provider),
    PocketMode(Mode),
    /// The one control on an on row. Sets a folder, sets a Cursor CSV, or clears that hint.
    ConnectionHint(Provider),
    Interval(u64),
    ActivityPage(usize),
    ActivityRows(Option<usize>),
    Detail(String),
    CloseDetail,
    CheckUpdate,
    UpdateNow,
    UpdateDelay,
}

/// Background work and tray events reach the window through here. Each message
/// wakes the window at once; nothing polls.
#[derive(Clone)]
struct Inbox {
    messages: Sender<RefreshMsg>,
    wake: futures::channel::mpsc::UnboundedSender<()>,
}
impl Inbox {
    fn send(&self, message: RefreshMsg) {
        if self.messages.send(message).is_ok() {
            let _ = self.wake.unbounded_send(());
        }
    }
}

enum RefreshMsg {
    /// The cached history, read from disk after the window opens.
    Loaded(Option<Snapshot>),
    Update(Arc<Snapshot>),
    Done(Result<Arc<Snapshot>, String>),
    Message(String),
    UpdateChecked {
        manual: bool,
        result: Result<token_usage::update::Check, String>,
    },
    UpdateInstalled(Result<token_usage::update::Install, String>),
    Menu(tray_icon::menu::MenuEvent),
    Tray(tray_icon::TrayIconEvent),
    /// The app was started again.
    #[cfg(target_os = "linux")]
    Show,
    /// The tray icon is there, or why it is not yet.
    #[cfg(target_os = "linux")]
    TrayState(Result<(), String>),
    /// A notification was clicked.
    AlertOpened,
    AlertFailed(String),
    System(SystemState),
}

/// What the operating system says about the app, read when Settings needs it.
#[derive(Clone, Copy, PartialEq)]
struct SystemState {
    startup: token_usage::startup::State,
    alerts_blocked: bool,
}

pub struct Dashboard {
    config: Config,
    /// Shared with background work, so handing it off never copies the history.
    live: Arc<Snapshot>,
    /// Bumped whenever derived values must be recomputed.
    version: u64,
    /// The instant derived values are computed for; advances with `version`.
    now: chrono::DateTime<Utc>,
    /// Bumped on every settings change.
    config_revision: u64,
    derived: derived::Derived,
    has_records: [bool; Provider::COUNT],
    loading: bool,
    saver: Sender<Config>,
    page: Page,
    period: Period,
    /// The tool Activity is narrowed to.
    provider: Option<Provider>,
    mode: Mode,
    group: Group,
    /// The band that is open.
    open: Option<Provider>,
    /// Models and projects past the first few are listed too.
    all_rows: bool,
    /// Tab was the last way the window was used, so the focused control shows a ring.
    keyboard: bool,
    pocket_mode: Mode,
    /// Hovered chart and bar index, for dimming the other bars.
    hovered: Option<(&'static str, usize)>,
    /// Where the chart was last painted, so a mouse position maps to a day.
    plot_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// The main window's last saved position.
    placement: Option<token_usage::config::Placement>,
    /// The tool under the pointer in a list. The chart dims the others, and a
    /// limit shows its details.
    spotlight: Option<Provider>,
    /// Keyboard focus of each limit's band, which shows the same details.
    band_focus: [FocusHandle; Provider::COUNT],
    /// The band the keyboard is on, read at the start of each render.
    band_focused: Option<Provider>,
    refreshing: bool,
    pending_refresh: bool,
    /// The next refresh was asked for, so it also asks a tool that just failed.
    refresh_asked: bool,
    tray_asked: bool,
    /// The icon is there.
    tray_ready: bool,
    tray_error: Option<String>,
    last_minute: Instant,
    receiver: Receiver<RefreshMsg>,
    sender: Inbox,
    /// By the timer and by the clock: the timer can stand still during sleep.
    last_refresh: (Instant, SystemTime),
    focus: FocusHandle,
    toast: Option<(String, Instant)>,
    told: token_usage::alerts::Told,
    /// Why the last notification did not show.
    alert_error: Option<String>,
    system: Option<SystemState>,
    /// The app was started into the tray and its window was not shown yet.
    waiting: bool,
    /// Checks wait until then. At startup the network may not be up yet.
    start_at: Instant,
    tray: Option<tray::Tray>,
    /// The quick view popover, while it is open.
    pocket: Option<AnyWindowHandle>,
    /// When the popover last closed itself, so the tray click that caused it
    /// does not open it again straight away.
    pocket_closed: Option<Instant>,
    /// The main window, for the popover's "Open Token Usage".
    main_window: AnyWindowHandle,
    /// The tray icon's last reported screen rectangle, in physical pixels.
    tray_rect: Option<tray_icon::Rect>,
    activity_page: usize,
    activity_query: Entity<InputState>,
    activity_sort: Sort,
    activity_cost: CostFilter,
    _input_subscriptions: Vec<Subscription>,
    /// `None` shows as many rows as fit in the window.
    activity_rows: Option<usize>,
    detail: Option<String>,
    /// One file dialog at a time: it does not block the window behind it.
    dialog_open: bool,
    update_offer: Option<token_usage::update::Offer>,
    /// The version put off with Delay. The next launch asks again.
    update_delayed: Option<String>,
    /// When to look for a new version without being asked: at launch, then daily.
    update_next: token_usage::update::NextLook,
    update_checking: bool,
    update_busy: bool,
    /// Last paint of the connections page. `open` fills discovered homes off the UI thread.
    connections_view: Option<token_usage::connections::View>,
    connections_key: Option<(u64, u64)>,
    connections_wanted: Option<(u64, u64)>,
    connections_open_gen: u64,
    /// Newest full set waiting to be saved. A click replaces it; one write follows.
    connection_pending: Option<token_usage::connections::Choices>,
    connection_busy: bool,
    _appearance: Subscription,
    _activation: Subscription,
}

/// The app cannot be reached while a system dialog or menu runs its own loop
/// inside one of its calls. That passes, so messages wait this long and try again.
const BUSY_WAIT: Duration = Duration::from_millis(100);
/// How long checks wait after a start with the computer.
const STARTUP_WAIT: Duration = Duration::from_secs(30);

impl Dashboard {
    /// `in_tray` starts without the window, which then waits to be asked for.
    pub fn new(in_tray: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (messages, receiver) = mpsc::channel();
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
        let sender = Inbox { messages, wake };
        {
            let inbox = sender.clone();
            tray_icon::menu::MenuEvent::set_event_handler(Some(move |event| {
                inbox.send(RefreshMsg::Menu(event));
            }));
            let inbox = sender.clone();
            tray_icon::TrayIconEvent::set_event_handler(Some(move |event| {
                inbox.send(RefreshMsg::Tray(event));
            }));
        }
        #[cfg(target_os = "linux")]
        {
            let inbox = sender.clone();
            window::on_second_start(move || inbox.send(RefreshMsg::Show));
        }
        let (config, error) = match Config::load() {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some(error.to_string())),
        };
        // History can be large: read it after the window is up.
        {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let snapshot = Store::open().and_then(|store| store.load()).ok().flatten();
                sender.send(RefreshMsg::Loaded(snapshot));
            });
        }
        // Settings are written by one thread in order, keeping only the latest.
        let (saver, saves) = mpsc::channel::<Config>();
        {
            let sender = sender.clone();
            std::thread::spawn(move || {
                while let Ok(mut config) = saves.recv() {
                    while let Ok(newer) = saves.try_recv() {
                        config = newer;
                    }
                    if let Err(error) = config.save() {
                        sender.send(RefreshMsg::Message(error.to_string()));
                    }
                }
            });
        }
        let start_at = if in_tray {
            Instant::now() + STARTUP_WAIT
        } else {
            Instant::now()
        };
        std::thread::spawn(token_usage::startup::follow_moved_app);
        token_usage::pricing::start(config.online);
        sync_components(config.dark, window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            if weak
                .update(cx, |view, _| view.tray_keeps_running())
                .unwrap_or(false)
            {
                window::hide(window, cx);
                false
            } else {
                cx.quit();
                true
            }
        });
        let activity_query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search models, tools or projects")
                .clean_on_escape()
        });
        let input_subscriptions = vec![
            // The component library moves the focus on Tab itself, so the key is
            // only watched here.
            cx.observe_keystrokes(|view, event, _, cx| {
                if event.keystroke.key == "tab" && !view.keyboard {
                    view.keyboard = true;
                    cx.notify();
                }
            }),
            // The input paints the keystroke itself. Filtering starts in the
            // background at once and replaces any search still running.
            cx.subscribe(&activity_query, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.activity_page = 0;
                    view.ensure_derived(cx);
                    cx.notify();
                }
            }),
        ];
        let view = Self {
            config,
            live: Arc::new(Snapshot::default()),
            version: 0,
            now: Utc::now(),
            config_revision: 0,
            derived: Default::default(),
            has_records: [false; Provider::COUNT],
            loading: true,
            saver,
            page: Page::Usage,
            period: Period::Month,
            provider: None,
            mode: Mode::Limits,
            group: Group::Tool,
            open: None,
            all_rows: false,
            keyboard: false,
            pocket_mode: Mode::Limits,
            hovered: None,
            plot_bounds: Default::default(),
            placement: None,
            spotlight: None,
            band_focus: std::array::from_fn(|_| cx.focus_handle().tab_index(0).tab_stop(true)),
            band_focused: None,
            refreshing: false,
            pending_refresh: false,
            refresh_asked: false,
            tray_asked: false,
            tray_ready: false,
            tray_error: None,
            last_minute: Instant::now(),
            receiver,
            sender,
            last_refresh: (Instant::now(), SystemTime::now()),
            focus,
            toast: error.map(|error| (error, Instant::now())),
            told: token_usage::alerts::Told::load(),
            alert_error: None,
            system: None,
            waiting: in_tray,
            start_at,
            tray: None,
            pocket: None,
            pocket_closed: None,
            main_window: window.window_handle(),
            tray_rect: None,
            activity_page: 0,
            activity_query,
            activity_sort: Sort::new(Column::Time),
            activity_cost: CostFilter::All,
            _input_subscriptions: input_subscriptions,
            activity_rows: None,
            detail: None,
            dialog_open: false,
            update_offer: None,
            update_delayed: None,
            update_next: token_usage::update::NextLook::after(
                start_at.saturating_duration_since(Instant::now()),
            ),
            update_checking: false,
            update_busy: false,
            connections_view: None,
            connections_key: None,
            connections_wanted: None,
            connections_open_gen: 0,
            connection_pending: None,
            connection_busy: false,
            _appearance: cx.observe_window_appearance(window, |view, window, cx| {
                let dark = view.config.dark;
                window.defer(cx, move |window, _| {
                    window::apply_theme(window, dark);
                });
            }),
            // The person may be back from changing the system's own settings.
            _activation: cx.observe_window_activation(window, |view, window, cx| {
                if !window.is_window_active() {
                    return;
                }
                if view.waiting && cfg!(windows) {
                    view.show_window(window, cx);
                }
                view.waiting = false;
                if view.page == Page::Settings {
                    view.read_system();
                }
            }),
        };
        // Messages are handled the moment they arrive. Wakes that pile up while
        // the window is busy fold into one pass.
        cx.spawn_in(window, async move |view, cx| {
            use futures::StreamExt;
            while woken.next().await.is_some() {
                while woken.try_recv().is_ok() {}
                while cx
                    .update(|window, cx| view.update(cx, |view, cx| view.drain(window, cx)))
                    .is_err()
                {
                    if view.upgrade().is_none() {
                        return;
                    }
                    cx.background_executor().timer(BUSY_WAIT).await;
                }
            }
        })
        .detach();
        // Clocks: scheduled refresh, the minute rollover and toast expiry. Each
        // pass is a few comparisons and repaints only when something changed.
        cx.spawn_in(window, async move |view, cx| {
            loop {
                // A look that finds the app busy is skipped; the next one catches up.
                if cx
                    .update(|window, cx| view.update(cx, |view, cx| view.housekeep(window, cx)))
                    .is_err()
                    && view.upgrade().is_none()
                {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
        view
    }
    fn data(&self) -> &Snapshot {
        &self.live
    }
    fn theme(&self) -> Theme {
        Theme::new(self.config.dark)
    }
    fn money(&self, value: f64) -> String {
        if self.config.privacy {
            analytics::hidden_value().into()
        } else {
            views::dollars(value)
        }
    }
    fn number(&self, value: u64) -> String {
        if self.config.privacy {
            analytics::hidden_value().into()
        } else {
            analytics::compact(value)
        }
    }
    fn message(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toast = Some((text.into(), Instant::now()));
        cx.notify();
    }
    /// Queues the settings for the saver thread; the UI never waits on disk.
    fn save(&mut self, cx: &mut Context<Self>) {
        self.config_revision += 1;
        let _ = self.saver.send(self.config.clone());
        cx.notify();
    }
    /// Marks every derived value out of date.
    fn invalidate(&mut self) {
        self.version += 1;
        self.now = Utc::now();
    }
    fn set_live(&mut self, snapshot: Arc<Snapshot>) {
        let mut has_records = [false; Provider::COUNT];
        for record in &snapshot.records {
            has_records[record.provider.index()] = true;
        }
        self.has_records = has_records;
        self.live = snapshot;
        self.invalidate();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing || self.loading {
            self.pending_refresh = true;
            return;
        }
        self.refreshing = true;
        self.pending_refresh = false;
        // Here and not at the click: a check still running could fail in between.
        if std::mem::take(&mut self.refresh_asked) {
            providers::antigravity::ask_again();
        }
        self.last_refresh = (Instant::now(), SystemTime::now());
        let config = self.config.clone();
        let previous = self.live.clone();
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let sender_done = sender.clone();
            // Accounts report in bursts. Publish at most a few intermediate
            // copies of the history; the final result always follows.
            let last = std::cell::Cell::new(None::<Instant>);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                providers::collect_with(&config, &previous, |snapshot| {
                    if last
                        .get()
                        .is_none_or(|at| at.elapsed() >= Duration::from_millis(300))
                    {
                        last.set(Some(Instant::now()));
                        sender.send(RefreshMsg::Update(Arc::new(snapshot.clone())));
                    }
                })
            }));
            let result = match result {
                Ok(result) => result.map(Arc::new).map_err(|error| error.to_string()),
                Err(_) => Err("Usage scan stopped unexpectedly. Refresh to retry.".into()),
            };
            sender_done.send(RefreshMsg::Done(result));
        });
        cx.notify();
    }
    /// `open` may stat default homes, so it runs off the UI thread.
    fn schedule_connections_open(&mut self, cx: &mut Context<Self>) {
        if self.connection_busy || self.connection_pending.is_some() {
            return;
        }
        let key = (self.config_revision, self.version);
        if self.connections_wanted == Some(key) || self.connections_key == Some(key) {
            return;
        }
        self.connections_open_gen = self.connections_open_gen.wrapping_add(1);
        let generation = self.connections_open_gen;
        self.connections_wanted = Some(key);
        let config = self.config.clone();
        let snapshot = self.live.clone();
        cx.spawn(async move |view, cx| {
            let painted = cx
                .background_executor()
                .spawn(
                    async move { token_usage::connections::Reading::new(config).open(&snapshot) },
                )
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.connections_open_gen != generation || view.connections_wanted != Some(key) {
                    return;
                }
                if view.connection_busy || view.connection_pending.is_some() {
                    view.connections_wanted = None;
                    return;
                }
                view.connections_view = Some(painted);
                view.connections_key = Some(key);
                view.connections_wanted = None;
                cx.notify();
            });
        })
        .detach();
    }
    fn connection_choices(&self) -> token_usage::connections::Choices {
        if let Some(choices) = &self.connection_pending {
            return choices.clone();
        }
        if let Some(view) = &self.connections_view {
            return token_usage::connections::Choices::from(view);
        }
        token_usage::connections::Reading::new(self.config.clone()).draft()
    }
    fn set_connection(&mut self, provider: Provider, on: bool, cx: &mut Context<Self>) {
        self.revise_connections(provider, |choice| choice.on = on, cx);
    }
    fn revise_connections(
        &mut self,
        provider: Provider,
        change: impl FnOnce(&mut token_usage::connections::Choice),
        cx: &mut Context<Self>,
    ) {
        self.connections_open_gen = self.connections_open_gen.wrapping_add(1);
        let mut choices = self.connection_choices();
        change(choices.get_mut(provider));
        if self.connections_view.is_none() {
            self.connections_view = Some(
                token_usage::connections::Reading::new(self.config.clone()).recall(&self.live),
            );
        }
        if let Some(view) = &mut self.connections_view {
            view.row_mut(provider)
                .preview(choices.get(provider), self.config.privacy);
        }
        self.connection_pending = Some(choices);
        self.pump_connections(cx);
    }
    fn pump_connections(&mut self, cx: &mut Context<Self>) {
        if self.connection_busy {
            return;
        }
        let Some(choices) = self.connection_pending.take() else {
            return;
        };
        self.connection_busy = true;
        let config = self.config.clone();
        let snapshot = self.live.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut reading = token_usage::connections::Reading::new(config);
                        reading
                            .choose(&snapshot, choices)
                            .map(|painted| (reading, painted))
                    }));
                    match outcome {
                        Ok(result) => result,
                        Err(_) => Err(token_usage::connections::Reject {
                            message: "The connection change could not be saved".into(),
                        }),
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.connection_busy = false;
                match result {
                    Ok((reading, painted)) => {
                        reading.store(&mut view.config);
                        if view.connection_pending.is_none() {
                            view.connections_view = Some(painted);
                        }
                        view.save(cx);
                        let key = (view.config_revision, view.version);
                        view.connections_key = Some(key);
                        view.connections_wanted = Some(key);
                        view.refresh_asked = true;
                        view.refresh(cx);
                    }
                    Err(reject) => {
                        if view.connection_pending.is_none() {
                            view.message(reject.message, cx);
                            view.connections_view = Some(
                                token_usage::connections::Reading::new(view.config.clone())
                                    .recall(&view.live),
                            );
                            view.connections_key = None;
                            view.connections_wanted = None;
                        }
                    }
                }
                view.pump_connections(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn check_update(&mut self, manual: bool, cx: &mut Context<Self>) {
        // It would put the release in place of the build being tried out.
        if token_usage::development() {
            if manual {
                self.message("A build from cargo run does not update itself.", cx);
            }
            return;
        }
        if self.update_checking || self.update_busy {
            if manual {
                self.message("Checking for updates.", cx);
            }
            return;
        }
        self.update_checking = true;
        if manual {
            self.message("Checking for updates.", cx);
        }
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let result = token_usage::update::check();
            sender.send(RefreshMsg::UpdateChecked { manual, result });
        });
        cx.notify();
    }
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = self.update_offer.clone() else {
            return;
        };
        if self.update_busy {
            return;
        }
        self.update_busy = true;
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let result = token_usage::update::install(&offer);
            sender.send(RefreshMsg::UpdateInstalled(result));
        });
        cx.notify();
    }
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    fn housekeep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tray_asked {
            self.tray_asked = true;
            #[cfg(target_os = "linux")]
            {
                self.tray = Some(tray::start(self.start_at, self.sender.clone()));
            }
            #[cfg(not(target_os = "linux"))]
            match tray::create() {
                Ok(tray) => {
                    self.tray = Some(tray);
                    self.tray_ready = true;
                    #[cfg(target_os = "macos")]
                    {
                        window::configure_tray_app();
                        if !self.waiting {
                            window::show(window, cx);
                        }
                    }
                }
                Err(error) => self.tray_failed(error.to_string(), window, cx),
            }
            self.update_tray();
        }
        if self.update_next.due() {
            self.check_update(false, cx);
        }
        if token_usage::pricing::take_updated() {
            self.invalidate();
            cx.notify();
        }
        // Opening the app again on Windows shows the window from outside this
        // process. It still has to go where it was last left.
        if self.waiting && window::visible(window) {
            self.show_window(window, cx);
        } else if !self.waiting {
            self.remember_placement(window, cx);
        }
        if self.last_minute.elapsed() >= Duration::from_secs(60) {
            self.last_minute = Instant::now();
            self.invalidate();
            self.update_tray();
            self.check_alerts();
            cx.notify();
        }
        if self.pending_refresh
            && !self.refreshing
            && !self.loading
            && self.start_at <= Instant::now()
        {
            self.refresh(cx);
        }
        if !self.refreshing
            && !self.loading
            && refresh_due(
                self.last_refresh.0.elapsed(),
                self.last_refresh.1.elapsed().unwrap_or_default(),
                Duration::from_secs(self.config.refresh_seconds),
            )
        {
            self.refresh(cx);
        }
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, time)| time.elapsed() > Duration::from_secs(12))
        {
            self.toast = None;
            cx.notify();
        }
    }
    /// Saves where the main window sits, once it has stopped moving, so the
    /// next launch opens it in the same place.
    fn remember_placement(&mut self, window: &Window, cx: &mut Context<Self>) {
        let bounds = match window.window_bounds() {
            WindowBounds::Windowed(bounds)
            | WindowBounds::Maximized(bounds)
            | WindowBounds::Fullscreen(bounds) => bounds,
        };
        let placement = token_usage::config::Placement {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
        };
        // Windows parks minimized windows far off screen.
        if placement.x < -20_000. || placement.y < -20_000. || placement.width < 420. {
            return;
        }
        if self.placement == Some(placement) {
            return;
        }
        let first = self.placement.is_none();
        self.placement = Some(placement);
        if !first {
            cx.background_executor()
                .spawn(async move {
                    let _ = placement.save();
                })
                .detach();
        }
    }
    fn drain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Apply only the newest history among the waiting messages.
        let mut latest = None;
        let mut checked = false;
        let mut restart_for_update = false;
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                RefreshMsg::Loaded(snapshot) => {
                    self.loading = false;
                    if let Some(mut snapshot) = snapshot {
                        for provider in &mut snapshot.providers {
                            provider.stale = true;
                        }
                        latest = Some(Arc::new(snapshot));
                    }
                    self.pending_refresh = true;
                }
                RefreshMsg::Update(snapshot) => latest = Some(snapshot),
                RefreshMsg::Done(result) => {
                    self.refreshing = false;
                    match result {
                        Ok(snapshot) => {
                            latest = Some(snapshot);
                            checked = true;
                        }
                        Err(error) => self.message(error, cx),
                    }
                }
                RefreshMsg::Message(text) => self.message(text, cx),
                RefreshMsg::UpdateChecked { manual, result } => {
                    self.update_checking = false;
                    // A look the person asked for counts as the day's look too.
                    self.update_next = token_usage::update::NextLook::after(if result.is_ok() {
                        token_usage::update::LOOK_AGAIN
                    } else {
                        token_usage::update::LOOK_RETRY
                    });
                    match result {
                        Ok(token_usage::update::Check::Available(offer)) => {
                            let show = manual
                                || token_usage::update::offer_unasked(
                                    &offer.version,
                                    token_usage::update::current_version(),
                                    self.update_delayed.as_deref(),
                                );
                            if show {
                                self.update_delayed = None;
                                self.update_offer = Some(offer);
                            }
                        }
                        Ok(token_usage::update::Check::Current) => {
                            self.update_offer = None;
                            if manual {
                                self.message("Token Usage is up to date.", cx);
                            }
                        }
                        Ok(token_usage::update::Check::MissingDownload { version }) => {
                            if manual {
                                self.message(
                                    format!("Version {version} has no download for this system."),
                                    cx,
                                );
                            }
                        }
                        Ok(token_usage::update::Check::Unsupported) => {
                            if manual {
                                self.message(
                                    "Updates are available for Windows x64 and Apple Silicon Macs.",
                                    cx,
                                );
                            }
                        }
                        Err(error) => {
                            if manual {
                                self.message(error, cx);
                            }
                        }
                    }
                }
                RefreshMsg::Menu(event) => {
                    if self.menu_event(event, window, cx) {
                        return;
                    }
                }
                RefreshMsg::Tray(event) => self.tray_event(event, window, cx),
                #[cfg(target_os = "linux")]
                RefreshMsg::Show => self.show_window(window, cx),
                #[cfg(target_os = "linux")]
                RefreshMsg::TrayState(Ok(())) => {
                    self.tray_ready = true;
                    self.tray_error = None;
                }
                #[cfg(target_os = "linux")]
                RefreshMsg::TrayState(Err(error)) => self.tray_failed(error, window, cx),
                RefreshMsg::AlertOpened => {
                    self.perform(UiAction::Mode(Mode::Limits), window, cx);
                    self.show_window(window, cx);
                }
                RefreshMsg::AlertFailed(error) => {
                    self.alert_error = Some(format!("Notifications could not be shown. {error}"));
                }
                RefreshMsg::System(state) => self.system = Some(state),
                RefreshMsg::UpdateInstalled(result) => {
                    self.update_busy = false;
                    match result {
                        Ok(token_usage::update::Install::Restarting) => {
                            self.message("Restarting to finish the update.", cx);
                            restart_for_update = true;
                        }
                        Ok(token_usage::update::Install::Opened(text)) => {
                            self.update_offer = None;
                            self.message(text, cx);
                        }
                        Err(text) => self.message(text, cx),
                    }
                }
            }
            cx.notify();
        }
        if restart_for_update {
            cx.quit();
            return;
        }
        if let Some(snapshot) = latest {
            self.set_live(snapshot);
            self.update_tray();
        }
        if checked {
            self.check_alerts();
        }
        if self.pending_refresh
            && !self.refreshing
            && !self.loading
            && self.start_at <= Instant::now()
        {
            self.refresh(cx);
        }
    }
    /// Returns true when the app is quitting.
    fn menu_event(
        &mut self,
        event: tray_icon::menu::MenuEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        {
            if let Some(tray) = &self.tray {
                let action = if event.id == tray.overview {
                    Some(UiAction::Page(Page::Usage))
                } else if event.id == tray.compact {
                    Some(UiAction::Compact)
                } else if event.id == tray.refresh {
                    Some(UiAction::Refresh)
                } else if event.id == tray.quit {
                    Some(UiAction::Quit)
                } else {
                    None
                };
                if let Some(action) = action {
                    let show_window = matches!(action, UiAction::Page(_));
                    let quit = matches!(action, UiAction::Quit);
                    self.perform(action, window, cx);
                    if quit {
                        return true;
                    }
                    if show_window {
                        self.show_window(window, cx);
                    }
                }
            }
        }
        false
    }
    fn tray_event(
        &mut self,
        event: tray_icon::TrayIconEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use tray_icon::TrayIconEvent;
        let rect = match &event {
            TrayIconEvent::Click { rect, .. }
            | TrayIconEvent::DoubleClick { rect, .. }
            | TrayIconEvent::Enter { rect, .. }
            | TrayIconEvent::Move { rect, .. }
            | TrayIconEvent::Leave { rect, .. } => Some(*rect),
            _ => None,
        };
        if let Some(rect) = rect.filter(|rect| rect.size.width > 0) {
            self.tray_rect = Some(rect);
        }
        // A left click opens the quick view beside the icon. The menu, with the
        // full window and Quit, is on the right click.
        if let TrayIconEvent::Click {
            button: tray_icon::MouseButton::Left,
            button_state: tray_icon::MouseButtonState::Up,
            position,
            ..
        } = event
        {
            // Linux says where the click was, or 0, 0, but not where the icon is.
            if cfg!(target_os = "linux") && (position.x, position.y) != (0., 0.) {
                self.tray_rect = Some(tray_icon::Rect {
                    position,
                    size: tray_icon::dpi::PhysicalSize::new(1, 1),
                });
            }
            self.toggle_pocket(window, cx);
        }
    }
    fn visible_accounts(&self) -> Vec<&token_usage::model::ProviderStatus> {
        self.data()
            .providers
            .iter()
            .filter(|status| token_usage::config::listed_on_dashboard(&self.config, status))
            .collect()
    }
    fn spend(&self, totals: &analytics::Totals) -> String {
        totals
            .spend()
            .map(|cost| self.money(cost))
            .unwrap_or_else(|| analytics::empty_value().into())
    }
    fn event_cost(&self, record: &token_usage::model::UsageRecord) -> (String, String) {
        match analytics::record_cost(record) {
            Some((cost, false)) => (self.money(cost), "Reported".into()),
            Some((cost, true)) => (
                self.money(cost),
                format!("Estimated{}API rate", analytics::separator()),
            ),
            None => (analytics::empty_value().into(), "No public rate".into()),
        }
    }
    fn show_window(&mut self, window: &Window, cx: &App) {
        self.waiting = false;
        window::show(window, cx);
    }
    /// Sends a notification for whatever is new since the last look. Returns
    /// whether there was anything to say.
    fn check_alerts(&mut self) -> bool {
        if !self.config.alerts || self.loading {
            return false;
        }
        let mut told = std::mem::take(&mut self.told);
        let alerts = told.check(self.visible_accounts(), self.now);
        self.told = told;
        if alerts.is_empty() {
            return false;
        }
        let told = self.told.clone();
        std::thread::spawn(move || told.save());
        for notice in outlook::notices(&alerts, self.config.privacy, self.now) {
            self.notify(notice);
        }
        true
    }
    fn notify(&mut self, notice: outlook::Notice) {
        self.alert_error = None;
        notify::send(notice, self.sender.clone());
    }
    /// Asks the operating system for the state of the switches it owns.
    fn read_system(&self) {
        let sender = self.sender.clone();
        // With alerts off, the system is not asked about notifications at all.
        let alerts = self.config.alerts;
        std::thread::spawn(move || {
            sender.send(RefreshMsg::System(SystemState {
                startup: startup_state(),
                alerts_blocked: alerts && notify::blocked(),
            }));
        });
    }
    fn tray_failed(&mut self, error: String, window: &Window, cx: &mut Context<Self>) {
        self.tray_error = Some(error);
        // Without the icon there would be no way to the window.
        if self.waiting {
            self.show_window(window, cx);
        }
        self.message(
            "System tray could not be initialized. Close the window to quit.",
            cx,
        );
    }
    /// Whether closing the window leaves the app running. On Linux the icon can
    /// still be on its way then.
    fn tray_keeps_running(&self) -> bool {
        self.tray.is_some() && self.tray_error.is_none()
    }
    /// The menu bar and system tray stay icon-only. No limit or usage text.
    /// The icon gains a dot when an allowance will run out before it resets,
    /// and the hover text names the first one.
    fn update_tray(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let first = self
            .limit_rows()
            .into_iter()
            .filter_map(|row| row.out_at().map(|at| (at, row.subject())))
            .min();
        let note = match &first {
            Some((at, subject)) if !self.config.privacy => Some(format!(
                "{subject} runs out {}",
                outlook::about(*at, self.now)
            )),
            _ => None,
        };
        if let Some(tray) = &mut self.tray {
            tray.show(first.is_some(), note);
        }
    }
    /// Goes on with the path once a file dialog is answered. The dialog is never
    /// waited for inside a click: on Windows and macOS it keeps handling the
    /// app's own events, which would then find the app locked by that click.
    fn after_dialog(
        &mut self,
        dialog: impl AsyncFnOnce() -> Option<rfd::FileHandle> + 'static,
        then: impl FnOnce(&mut Self, std::path::PathBuf, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.dialog_open, true) {
            return;
        }
        cx.spawn(async move |view, cx| {
            let picked = dialog().await;
            let _ = view.update(cx, |view, cx| {
                view.dialog_open = false;
                if let Some(file) = picked {
                    then(view, file.path().to_path_buf(), cx);
                }
            });
        })
        .detach();
    }
    fn perform(&mut self, action: UiAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            UiAction::Noop => {}
            UiAction::Page(page) => {
                self.page = page;
                self.detail = None;
                if page == Page::Settings {
                    self.read_system();
                }
                window.focus(&self.focus, cx);
            }
            UiAction::Period(period) => {
                self.period = period;
                self.activity_page = 0;
                self.hovered = None;
            }
            UiAction::Provider(provider) => {
                self.provider = provider;
                self.activity_page = 0;
                self.hovered = None;
            }
            UiAction::Refresh => {
                self.refresh_asked = true;
                self.refresh(cx)
            }
            UiAction::Sort(table, column) => match table {
                Table::Activity => {
                    self.activity_sort.select(column);
                    self.activity_page = 0;
                }
            },
            UiAction::ResetSort(table) => match table {
                Table::Activity => {
                    self.activity_sort.reset();
                    self.activity_page = 0;
                }
            },
            UiAction::CostFilter(table, filter) => match table {
                Table::Activity => {
                    self.activity_cost = filter;
                    self.activity_page = 0;
                }
            },
            UiAction::ClearFilters(table) => {
                self.provider = None;
                match table {
                    Table::Activity => {
                        self.activity_cost = CostFilter::All;
                        self.activity_page = 0;
                        self.activity_query
                            .update(cx, |input, cx| input.set_value("", window, cx));
                    }
                }
            }
            UiAction::Export => {
                // Writing can take a while for long histories; do it off the UI thread.
                let activity = (self.page == Page::Activity)
                    .then(|| self.derived.activity.value())
                    .flatten();
                let (data, config) = (self.live.clone(), self.listed_config());
                let (period, provider) = (self.period, self.provider);
                let dialog = async || {
                    rfd::AsyncFileDialog::new()
                        .add_filter("CSV", &["csv"])
                        .set_file_name("usage.csv")
                        .save_file()
                        .await
                };
                self.after_dialog(
                    dialog,
                    move |view, path, cx| {
                        view.message("Exporting...", cx);
                        cx.spawn(async move |view, cx| {
                            let result = cx
                                .background_executor()
                                .spawn(async move {
                                    let filtered = activity.map(|activity| Snapshot {
                                        records: activity.records().cloned().collect(),
                                        ..Default::default()
                                    });
                                    analytics::export_csv(
                                        &path,
                                        filtered.as_ref().unwrap_or(&data),
                                        &config,
                                        period,
                                        provider,
                                    )
                                })
                                .await;
                            let _ = view.update(cx, |view, cx| match result {
                                Ok(count) => {
                                    view.message(format!("Exported {count} usage records"), cx)
                                }
                                Err(error) => view.message(error.to_string(), cx),
                            });
                        })
                        .detach();
                    },
                    cx,
                );
            }
            UiAction::Online => {
                self.config.online = !self.config.online;
                self.save(cx);
                self.refresh_asked = true;
                self.refresh(cx);
                if !self.config.online {
                    self.message(
                        "Network disabled for future refreshes. Current requests may finish.",
                        cx,
                    );
                }
            }
            UiAction::Alerts => {
                self.config.alerts = !self.config.alerts;
                self.alert_error = None;
                self.save(cx);
                // Turning them on shows one, so it is plain that they work.
                if self.config.alerts && !self.check_alerts() {
                    self.notify(outlook::alerts_are_on());
                }
                self.read_system();
            }
            UiAction::Startup => {
                use token_usage::startup::{self, State};
                let on = self
                    .system
                    .is_some_and(|system| system.startup == State::On);
                if let Err(error) = startup::set(!on) {
                    self.message(error, cx);
                }
                self.read_system();
            }
            UiAction::Privacy => {
                self.config.privacy = !self.config.privacy;
                if self.config.privacy {
                    self.activity_query
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                self.save(cx);
                self.update_tray();
            }
            UiAction::SetDark(dark) => {
                if self.config.dark != dark {
                    self.perform(UiAction::Dark, window, cx);
                }
            }
            UiAction::Dark => {
                self.config.dark = !self.config.dark;
                sync_components(self.config.dark, window, cx);
                self.save(cx);
            }
            UiAction::Compact => self.toggle_pocket(window, cx),
            UiAction::Quit => cx.quit(),
            UiAction::CheckUpdate => self.check_update(true, cx),
            UiAction::UpdateNow => self.install_update(cx),
            UiAction::UpdateDelay => {
                if let Some(offer) = self.update_offer.take() {
                    self.update_delayed = Some(offer.version);
                    self.message("Update delayed. The next launch asks again.", cx);
                }
            }
            UiAction::Mode(mode) => {
                self.mode = mode;
                self.page = Page::Usage;
                self.hovered = None;
                self.spotlight = None;
                self.open = None;
            }
            UiAction::Group(group) => {
                self.group = group;
                self.spotlight = None;
                self.open = None;
                self.all_rows = false;
            }
            UiAction::Open(provider) => {
                self.open = (self.open != Some(provider)).then_some(provider);
            }
            UiAction::PocketMode(mode) => self.pocket_mode = mode,
            UiAction::ConnectionHint(provider) => {
                let hint = self.connection_choices().get(provider).hint.clone();
                if hint.is_some() {
                    self.revise_connections(provider, |choice| choice.hint = None, cx);
                } else if provider == Provider::Cursor {
                    let dialog = async || {
                        rfd::AsyncFileDialog::new()
                            .add_filter("Cursor usage export", &["csv"])
                            .pick_file()
                            .await
                    };
                    self.after_dialog(
                        dialog,
                        move |view, path, cx| {
                            view.message("Reading Cursor export...", cx);
                            view.revise_connections(
                                provider,
                                move |choice| {
                                    choice.hint =
                                        Some(token_usage::connections::Hint::Export(path));
                                },
                                cx,
                            );
                        },
                        cx,
                    );
                } else {
                    let dialog = async move || {
                        rfd::AsyncFileDialog::new()
                            .set_title(format!("Choose {} data folder", provider.name()))
                            .pick_folder()
                            .await
                    };
                    self.after_dialog(
                        dialog,
                        move |view, path, cx| {
                            view.revise_connections(
                                provider,
                                move |choice| {
                                    choice.hint =
                                        Some(token_usage::connections::Hint::Folder(path));
                                },
                                cx,
                            );
                        },
                        cx,
                    );
                }
            }
            UiAction::Interval(seconds) => {
                self.config.refresh_seconds = seconds;
                self.save(cx);
            }
            UiAction::ActivityPage(page) => self.activity_page = page,
            UiAction::ActivityRows(limit) => {
                self.activity_rows = limit;
                self.activity_page = 0;
            }
            UiAction::Detail(id) => self.detail = Some(id),
            UiAction::CloseDetail => self.detail = None,
        }
        cx.notify();
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let typing = self
            .activity_query
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if typing && !mods.control && !mods.platform {
            return;
        }
        let action = if (mods.control || mods.platform) && mods.shift {
            match key {
                "1" => Some(UiAction::Period(Period::Today)),
                "2" => Some(UiAction::Period(Period::Week)),
                "3" => Some(UiAction::Period(Period::Month)),
                "4" => Some(UiAction::Period(Period::Quarter)),
                _ => None,
            }
        } else if mods.control || mods.platform {
            match key {
                "r" => Some(UiAction::Refresh),
                "p" => Some(UiAction::Privacy),
                "q" => Some(UiAction::Quit),
                "1" => Some(UiAction::Mode(Mode::Limits)),
                "2" => Some(UiAction::Mode(Mode::Cost)),
                "3" => Some(UiAction::Mode(Mode::Tokens)),
                "4" => Some(UiAction::Page(Page::Activity)),
                "," => Some(UiAction::Page(Page::Settings)),
                _ => None,
            }
        } else {
            match key {
                "l" => Some(UiAction::Mode(Mode::Limits)),
                "c" => Some(UiAction::Mode(Mode::Cost)),
                "t" => Some(UiAction::Mode(Mode::Tokens)),
                "escape" => Some(UiAction::CloseDetail),
                "tab" => {
                    if mods.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    None
                }
                _ => None,
            }
        };
        if let Some(action) = action {
            self.perform(action, window, cx);
            cx.stop_propagation();
        }
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = timing::start();
        // Starts background work for anything out of date; renders what is ready.
        self.ensure_derived(cx);
        self.band_focused = Provider::ALL
            .into_iter()
            .find(|provider| self.band_focus[provider.index()].is_focused(window))
            .filter(|_| self.keyboard);
        let theme = self.theme();
        let viewport = window.viewport_size();
        // A window that draws its own frame, as on GNOME, keeps room for its shadow.
        let frame = gpui_component::window_paddings(window);
        let width = f32::from(viewport.width - frame.left - frame.right);
        let height = f32::from(viewport.height);
        let content = {
            let page = match self.page {
                Page::Usage => self.usage_page(width, cx).into_any_element(),
                Page::Activity => div()
                    .p(px(layout::page_padding(width, height)))
                    .child(self.activity(width, height, cx))
                    .into_any_element(),
                Page::Settings => div()
                    .p(px(layout::page_padding(width, height)))
                    .flex()
                    .justify_center()
                    .child(self.settings(width, height, cx))
                    .into_any_element(),
            };
            self.shell(width, page, cx).into_any_element()
        };
        let page = self.page.title();
        let root = div()
            .id("root")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .bg(rgb(theme.bg))
            .text_color(rgb(theme.ink))
            .font_family(body_font())
            .text_size(px(TYPE_BODY))
            .line_height(relative(1.4))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    if view.keyboard {
                        view.keyboard = false;
                        cx.notify();
                    }
                    if !view.focus.contains_focused(window, cx) {
                        window.focus(&view.focus, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(Self::key))
            .child(content)
            .when(self.update_offer.is_some(), |root| {
                root.child(self.update_banner(cx))
            })
            .when_some(self.toast.as_ref(), |root, (message, _)| {
                root.child(
                    div()
                        .absolute()
                        .bottom(px(SPACE_L))
                        .right(px(SPACE_L))
                        .max_w(px(480.))
                        .rounded(px(PANEL_RADIUS))
                        .bg(rgb(theme.ink))
                        .text_color(rgb(theme.panel))
                        .text_size(px(TYPE_BODY))
                        .px(px(SPACE_M))
                        .py(px(SPACE_S))
                        .shadow_lg()
                        .child(message.clone()),
                )
            });
        timing::finish(started, &format!("render {page}"), 2.);
        root
    }
}
/// Whether the next check is due, by the timer or by the clock. A computer that
/// slept through it wakes with a clock that is ahead. One set back stays at zero.
fn refresh_due(timer: Duration, clock: Duration, every: Duration) -> bool {
    timer >= every || clock >= every
}
fn startup_state() -> token_usage::startup::State {
    let state = token_usage::startup::state();
    #[cfg(target_os = "macos")]
    if state == token_usage::startup::State::On && notify::login_blocked() {
        return token_usage::startup::State::Blocked;
    }
    state
}
/// Shows the window of an app that is already running, as opening it from the
/// Dock or Finder should.
pub fn reopen(cx: &mut App) {
    // The main window opens first, and the quick view is never the only one.
    if let Some(main) = cx.windows().first().copied() {
        let _ = main.update(cx, |_, window, cx| window::show(window, cx));
    }
}
pub fn assets() -> Assets {
    Assets
}
/// Without the app's font the system one is used, which only looks different.
pub fn load_fonts(cx: &App) {
    if let Err(error) = cx.text_system().add_fonts(theme::fonts()) {
        eprintln!("The app font could not be loaded: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, refresh_due};
    #[test]
    fn a_check_missed_in_sleep_follows_on_waking() {
        let (second, every) = (Duration::from_secs(1), Duration::from_secs(1800));
        assert!(!refresh_due(second, second, every));
        assert!(refresh_due(every, Duration::ZERO, every));
        assert!(refresh_due(second, 16 * every, every));
    }
}
