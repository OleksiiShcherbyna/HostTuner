//! `htc`: the HostTuner client as a window of its own (GPUI, the toolkit of the Zed editor).
//! It drives HostTuner on servers over the system `ssh`; the part that does this is `tw-client`.
// Without this Windows opens a console beside the window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod alerts_tab;
mod chart;
mod compose_tab;
mod dialogs;
mod files_tab;
mod menus;
mod monitor;
mod notify;
mod procs_tab;
mod schedule_tab;
mod settings_window;
#[cfg(feature = "shots")]
mod shots;
mod tabs;
mod terminal_tab;
mod themes;
mod ui;
mod updater;
mod web_tab;
mod welcome;

use dialogs::{Block, Command, Done, Palette, Panel, ServerForm};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement, Render, StatefulInteractiveElement as _,
    Styled, Window, WindowOptions, div, px, size,
};
use gpui_component::{
    ActiveTheme, Disableable, Root, Sizable, WindowExt as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::NotificationType,
    scroll::ScrollableElement,
    v_flex,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tw_client::{
    account,
    i18n::{Lang, error_text, t, tf},
    model::Model,
    state::{self, App as Client},
};

const USAGE: &str = "htc — HostTuner client\n\n\
Usage: htc [--bin-dir DIR]\n\n\
  --bin-dir DIR   directory with the server files HostTuner-*-linux-TUI-{x86_64,aarch64}\n";

/// Width of the server list until it is dragged.
const SIDEBAR: f32 = 216.;

/// The same tabs as they are grouped on screen.
const GROUPS: [(&str, &[&str]); 4] = [
    (
        "g_state",
        &[
            "overview", "diagnose", "monitor", "alerts", "logs", "history", "report",
        ],
    ),
    ("g_security", &["security", "access", "updates"]),
    (
        "g_care",
        &[
            "terminal",
            "files",
            "disk",
            "backup",
            "services",
            "processes",
            "schedule",
            "containers",
            "web",
            "programs",
        ],
    ),
    ("g_tune", &["tune", "kernel"]),
];

/// The tabs of one server, in order.
/// What is read ahead for a server, with the name to show while it is read.
const PRELOAD: [(&str, &str); 15] = [
    ("files", "t_files"),
    ("fixes", "t_security"),
    ("access", "t_access"),
    ("accounts", "ppTitle"),
    ("services", "t_services"),
    ("svc-list", "svTitle"),
    ("health", "hlTitle"),
    ("docker", "t_containers"),
    ("programs", "t_programs"),
    ("backup", "t_backup"),
    ("history", "t_history"),
    ("logs", "t_logs"),
    ("kernel-state", "t_kernel"),
    ("disk", "t_disk"),
    ("docker-usage", "t_containers"),
];

/// Read in the background without holding the bar: these can take half a minute.
const PRELOAD_LATER: [&str; 2] = ["disk", "docker-usage"];

pub const TABS: [&str; 22] = [
    "overview",
    "diagnose",
    "updates",
    "programs",
    "security",
    "access",
    "tune",
    "services",
    "containers",
    "disk",
    "backup",
    "monitor",
    "logs",
    "kernel",
    "history",
    "report",
    "files",
    "terminal",
    "alerts",
    "processes",
    "web",
    "schedule",
];

/// A watched site that turned for the worse: what, which address, and a number (days left).
pub type SiteAlert = (&'static str, String, i64);

/// What to do when the jobs of a batch have ended.
pub type Cont = Box<dyn FnOnce(&mut Twc, Vec<Value>, &mut Window, &mut Context<Twc>)>;

struct Batch {
    ids: Vec<u64>,
    then: Cont,
}

/// Servers being dragged to a category; drawn under the pointer while they are.
#[derive(Clone)]
struct DraggedServers {
    ids: Vec<u64>,
    label: String,
}

impl Render for DraggedServers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .text_color(cx.theme().popover_foreground)
            .child(self.label.clone())
    }
}

pub struct Twc {
    pub m: Model,
    pub selected: Option<u64>,
    pub checked: BTreeSet<u64>,
    pub tab: usize,
    pub folded: HashSet<String>,
    /// The list shows tick boxes only while the person is choosing several servers.
    pub select_mode: bool,
    /// The box for a category's name, and the category being renamed (none: a new one).
    category_box: Option<(Option<String>, Entity<InputState>)>,
    /// The action shown on the cards of several servers, and which servers.
    pub bulk: Option<(String, Vec<u64>)>,
    pub bulk_programs: BTreeSet<String>,
    pub catalogue: bool,
    /// The two fields of the diagnosis tab, per server.
    pub diag: HashMap<u64, (Entity<InputState>, Entity<InputState>)>,
    batches: Vec<Batch>,
    ticks: u32,
    /// Cards the person has opened or closed: result logs, previews.
    pub open: HashSet<String>,
    /// What was loaded on its own when a tab was opened, once per server.
    auto: HashSet<(u64, &'static str)>,
    /// The client's own update: found, downloading, ready.
    pub update: updater::Updater,
    /// The version the person put off until the next start.
    update_later: Option<String>,
    update_seen: String,
    focus: gpui::FocusHandle,
    host_asked: HashSet<String>,
    /// What the monitoring tab has read from each server.
    pub series: HashMap<u64, monitor::Series>,
    last_metrics: Option<std::time::Instant>,
    pub monitor_paused: bool,
    pub monitor_window: usize,
    /// The container whose log is open, per server.
    pub logs_for: HashMap<u64, String>,
    /// The inputs of the journal tab: the service and the words to find, per server.
    pub log_inputs: HashMap<u64, (Entity<InputState>, Entity<InputState>)>,
    /// The boxes of the people card, and the service whose log is open.
    pub people_inputs: HashMap<u64, Vec<Entity<InputState>>>,
    /// Where the file browser of each server is.
    pub file_views: HashMap<u64, files_tab::Browser>,
    pub shown_log: HashMap<u64, String>,
    /// Journals narrowed to the marked lines.
    pub log_marked: HashSet<u64>,
    /// How the network picture of each server is seen: zoom, shift, moved blocks, the window.
    pub net_view: HashMap<u64, tabs::NetView>,
    /// The rail was opened or closed just now: its width glides.
    pub nav_moved: bool,
    /// Counts openings and closings of folders, so that each opening plays its slide again.
    pub fold_turns: u32,
    pub tunnel_kind: tw_client::tunnels::Kind,
    pub tunnel_inputs: Option<[Entity<InputState>; 3]>,
    pub tunnel_error: Option<String>,
    pub vpn_inputs: Option<[Entity<InputState>; 3]>,
    pub vpn_full: bool,
    pub vpn_show: bool,
    pub app_icon: std::sync::Arc<gpui::Image>,
    /// How many hours of the server's own history are shown, per server.
    pub trend_hours: HashMap<u64, u64>,
    /// The next upgrade of several servers goes one server at a time.
    pub rolling: bool,
    /// Servers whose log is read again every few seconds, and when it was last asked for.
    pub log_follow: HashSet<u64>,
    pub log_follow_at: Option<std::time::Instant>,
    /// The summary of all servers is shown while this server is the selected one.
    pub fleet: Option<Option<u64>>,
    pub prefs: tw_client::watch::Prefs,
    pub settings_window: Option<gpui::AnyWindowHandle>,
    /// The open shells, by server, and why one could not be opened.
    terminals: HashMap<u64, terminal_tab::Shells>,
    snippet_input: Option<Entity<InputState>>,
    exec_input: Option<Entity<InputState>>,
    /// The terminal over the whole window.
    term_full: bool,
    /// Installed fonts with prompt icons, looked up once.
    icon_fonts: Option<Vec<String>>,
    terminal_errors: HashMap<u64, String>,
    alert_forms: HashMap<u64, alerts_tab::Form>,
    /// Destination, S3 keys and the database tick of the backup tab.
    /// The compose file being edited on a server: its project and, once read, the editor.
    compose_edit: HashMap<u64, (String, Option<Entity<gpui_component::input::EditorState>>)>,
    /// Domain, target and e-mail of a new site.
    web_forms: HashMap<u64, [Entity<InputState>; 3]>,
    job_forms: HashMap<u64, [Entity<InputState>; 3]>,
    backup_forms: HashMap<u64, (Entity<InputState>, Entity<InputState>, bool)>,
    /// The kernel version and the own name typed in the Kernel tab.
    kernel_forms: HashMap<u64, (Entity<InputState>, Entity<InputState>)>,
    /// The menu inside the window, where the system has no bar for it.
    menu_bar: Option<Entity<gpui_component::menu::AppMenuBar>>,
    /// The edge of the server list is being dragged.
    resizing: bool,
    /// Whether the pointer is over the edge of the sidebar; nothing before it first was.
    edge_over: Option<bool>,
    /// When each server was last checked by the timer, so a failing server is not hammered.
    pub auto_tried: HashMap<u64, u64>,
    /// Servers whose tabs are being read all at once, and those where that was already done.
    pub preload: HashSet<u64>,
    pub preloaded: HashSet<u64>,
    /// Websites watched from this computer, their last answers, and the work in the background.
    pub sites: Vec<String>,
    pub site_input: Entity<InputState>,
    pub site_results: Arc<Mutex<HashMap<String, tw_client::sites::Outcome>>>,
    pub site_rev: Arc<AtomicU64>,
    pub site_seen: u64,
    pub site_busy: Arc<AtomicBool>,
    pub site_alerts: Arc<Mutex<Vec<SiteAlert>>>,
    pub site_auto: u64,
    /// The containers tab: the filter (`all`, `running`, `stopped`) and the search box, per server.
    pub cont_filter: HashMap<u64, &'static str>,
    pub cont_search: HashMap<u64, Entity<InputState>>,
    /// The network tools of the diagnosis tab, per server: the tool, the record type, the
    /// direction of iperf3, and the two boxes (target, port).
    pub tool_pick: HashMap<u64, (&'static str, &'static str, bool)>,
    pub tool_inputs: HashMap<u64, (Entity<InputState>, Entity<InputState>)>,
    /// A container being removed, per server: its name, with its volumes, with its image.
    pub removing: HashMap<u64, (String, bool, bool)>,
    /// The firewall form of the access tab: the port box and the protocol.
    pub access_form: HashMap<u64, (Entity<InputState>, &'static str)>,
    pub kernel_profile: HashMap<u64, &'static str>,
    /// Signed in: the window shows the program; before, it shows the welcome screen.
    signed_in: bool,
    welcome: Option<Entity<welcome::Welcome>>,
}

fn main() {
    // ssh starts this same program to ask for a password; see `ssh::askpass`.
    if std::env::var_os(tw_client::ssh::ASKPASS_MARK).is_some() {
        std::process::exit(tw_client::ssh::askpass());
    }
    let mut bin_dir: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bin-dir" => match args.next() {
                Some(dir) => bin_dir = Some(dir.into()),
                None => return eprintln!("htc: --bin-dir needs a path"),
            },
            "-h" | "--help" => return print!("{USAGE}"),
            "-V" | "--version" => return println!("htc {}", env!("CARGO_PKG_VERSION")),
            // macOS adds a process serial number when an app is opened from Finder.
            other if other.starts_with("-psn_") => {}
            other => return eprintln!("htc: unknown argument {other}\n{USAGE}"),
        }
    }
    let app = Arc::new(Client::new(state::config_dir(), bin_dir));
    gpui_platform::application()
        .with_assets(gpui_kit_assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            themes::apply(&tw_client::watch::Prefs::load(&state::config_dir()), cx);
            let options = WindowOptions {
                window_min_size: Some(size(px(900.), px(600.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("HostTuner".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| Twc::new(app, window, cx));
                menus::set(view.read(cx).m.lang, cx);
                if !cfg!(target_os = "macos") {
                    let bar = gpui_component::menu::AppMenuBar::new(cx);
                    view.update(cx, |this, _| this.menu_bar = Some(bar));
                }
                menus::bind(view.clone(), window.window_handle(), cx);
                // Tunnels are ssh processes of their own: they stop with the window.
                cx.on_app_quit(|_| async {
                    tw_client::tunnels::stop_all();
                })
                .detach();
                // The settings window does not keep the program alive by itself.
                let main_id = window.window_handle().window_id();
                cx.on_window_closed(move |cx, _| {
                    if cx.windows().iter().all(|w| w.window_id() != main_id) {
                        cx.quit();
                    }
                })
                .detach();
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach();
            cx.activate(true);
        });
}

gpui::actions!(twc, [OpenPalette]);

impl Twc {
    pub fn palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Palette::open(self, window, cx);
    }

    pub fn command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Server(id) => {
                self.selected = Some(id);
                self.checked.clear();
            }
            Command::Tab(i) => {
                self.tab = i;
                self.fleet = None;
            }
            Command::Check => {
                if let Some(id) = self.selected {
                    self.act(id, "overview", json!({}), window, cx);
                }
            }
            Command::CheckAll => {
                let ids: Vec<u64> = self
                    .m
                    .servers()
                    .iter()
                    .filter_map(|s| s["id"].as_u64())
                    .collect();
                for id in ids {
                    self.act(id, "overview", json!({}), window, cx);
                }
            }
            Command::AddServer => ServerForm::open(self, None, window, cx),
            Command::Fleet => {
                self.checked.clear();
                self.fleet = Some(self.selected);
            }
            Command::Language(code) => self.set_language(Lang::from_code(code), cx),
        }
        cx.notify();
    }

    fn new(app: Arc<Client>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let system = std::env::var("LANG")
            .ok()
            .map(|l| {
                if l.starts_with("en") {
                    Lang::En
                } else {
                    Lang::Ru
                }
            })
            .unwrap_or(Lang::Ru);
        // What was chosen in the program wins over what the system says.
        let lang = match tw_client::watch::Prefs::load(&state::config_dir()).language {
            1 => Lang::Ru,
            2 => Lang::En,
            _ => system,
        };
        let mut this = Self {
            m: Model::new(app, lang),
            selected: None,
            checked: BTreeSet::new(),
            tab: 0,
            folded: HashSet::new(),
            select_mode: false,
            category_box: None,
            bulk: None,
            bulk_programs: BTreeSet::new(),
            catalogue: false,
            diag: HashMap::new(),
            batches: Vec::new(),
            host_asked: HashSet::new(),
            ticks: 0,
            open: HashSet::new(),
            auto: HashSet::new(),
            update: updater::Updater::start(
                !tw_client::watch::Prefs::load(&state::config_dir()).manual_updates,
            ),
            update_later: None,
            update_seen: String::new(),
            focus: cx.focus_handle(),
            signed_in: account::signed_in_before(&state::config_dir()),
            welcome: None,
            series: HashMap::new(),
            last_metrics: None,
            monitor_paused: false,
            monitor_window: 100,
            logs_for: HashMap::new(),
            log_inputs: HashMap::new(),
            people_inputs: HashMap::new(),
            file_views: HashMap::new(),
            shown_log: HashMap::new(),
            log_marked: HashSet::new(),
            net_view: HashMap::new(),
            nav_moved: false,
            fold_turns: 0,
            tunnel_kind: tw_client::tunnels::Kind::Local,
            tunnel_inputs: None,
            tunnel_error: None,
            vpn_inputs: None,
            vpn_full: false,
            vpn_show: false,
            app_icon: std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../assets/app-icon.png").to_vec(),
            )),
            trend_hours: HashMap::new(),
            rolling: false,
            log_follow: HashSet::new(),
            log_follow_at: None,
            fleet: None,
            prefs: tw_client::watch::Prefs::load(&state::config_dir()),
            settings_window: None,
            terminals: HashMap::new(),
            snippet_input: None,
            exec_input: None,
            term_full: false,
            icon_fonts: None,
            terminal_errors: HashMap::new(),
            alert_forms: HashMap::new(),
            backup_forms: HashMap::new(),
            kernel_forms: HashMap::new(),
            web_forms: HashMap::new(),
            job_forms: HashMap::new(),
            compose_edit: HashMap::new(),
            menu_bar: None,
            resizing: false,
            edge_over: None,
            auto_tried: HashMap::new(),
            preload: HashSet::new(),
            preloaded: HashSet::new(),
            sites: tw_client::sites::load(&state::config_dir()),
            site_input: cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com")),
            site_results: Arc::default(),
            site_rev: Arc::default(),
            site_seen: 0,
            site_busy: Arc::default(),
            site_alerts: Arc::default(),
            site_auto: state::now(),
            cont_filter: HashMap::new(),
            cont_search: HashMap::new(),
            tool_pick: HashMap::new(),
            tool_inputs: HashMap::new(),
            removing: HashMap::new(),
            access_form: HashMap::new(),
            kernel_profile: HashMap::new(),
        };
        window.focus(&this.focus, cx);
        this.selected = this.m.servers().first().and_then(|s| s["id"].as_u64());
        if this.prefs.reopen_last
            && let Some(id) = this
                .m
                .servers()
                .iter()
                .filter_map(|s| s["id"].as_u64())
                .find(|id| *id == this.prefs.last_server)
        {
            this.selected = Some(id);
        }
        this.apply_connection();
        #[cfg(feature = "shots")]
        this.show_for_picture(window, cx);
        // The jobs run on their own threads; the window looks at them often while something
        // runs, so that an answer shows at once, and twice a second otherwise.
        cx.spawn_in(window, async move |view, cx| {
            let mut wait = 500;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(wait))
                    .await;
                let seen = view.update_in(cx, |this, window, cx| {
                    this.tick(window, cx);
                    let busy = this.m.data["jobs"].as_array().is_some_and(|jobs| {
                        jobs.iter()
                            .any(|j| matches!(j["state"].as_str(), Some("queued" | "running")))
                    });
                    (busy, window.is_window_active())
                });
                match seen {
                    // A window nobody looks at, with nothing running, wakes up rarely.
                    Ok((busy, active)) => {
                        wait = match (busy, active) {
                            (true, _) => 60,
                            (false, true) => 500,
                            (false, false) => 2000,
                        }
                    }
                    Err(_) => break,
                }
            }
        })
        .detach();
        this
    }

    /// The person has registered or signed in: the program opens.
    pub fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.signed_in = true;
        self.welcome = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn lang(&self) -> Lang {
        self.m.lang
    }

    /// Runs `then` when all these jobs have ended.
    pub fn push_batch(&mut self, ids: Vec<u64>, then: Cont) {
        self.batches.push(Batch { ids, then });
    }

    pub fn tr(&self, key: &str) -> String {
        t(self.m.lang, key)
    }

    /// Seconds between readings on Monitoring.
    pub fn monitor_every(&self) -> u64 {
        match self.prefs.monitor_every {
            0 => monitor::EVERY,
            n => u64::from(n),
        }
    }

    /// What the settings say about reaching a server, handed to the SSH layer.
    pub fn apply_connection(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        let or = |n: u32| if n == 0 { 15 } else { n };
        tw_client::ssh::CONNECT_TIMEOUT.store(or(self.prefs.ssh_timeout), Relaxed);
        tw_client::ssh::KEEP_ALIVE.store(or(self.prefs.ssh_alive), Relaxed);
    }

    pub fn trf(&self, key: &str, values: &[(&str, String)]) -> String {
        tf(self.m.lang, key, values)
    }

    pub fn toast(
        &self,
        kind: NotificationType,
        text: impl Into<String>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let text: String = text.into();
        window.push_notification((kind, text), cx);
    }

    pub fn error(&self, text: impl Into<String>, window: &mut Window, cx: &mut App) {
        self.toast(NotificationType::Error, text, window, cx);
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.update_label();
        let mut changed = shown != self.update_seen;
        if changed && let updater::State::Failed(e) = self.update.state() {
            let text = self.trf("updateFailed", &[("e", e)]);
            self.toast(NotificationType::Error, text, window, cx);
        }
        self.update_seen = shown;
        self.poll_metrics(window, cx);
        self.follow_logs(window, cx);
        self.auto_check(window, cx);
        self.preload_tabs(window, cx);
        self.announce_sites(window, cx);
        let rev = self.site_rev.load(Ordering::SeqCst);
        if rev != self.site_seen {
            self.site_seen = rev;
            cx.notify();
        }
        // Taken, not copied: polling replaces it anyway.
        let before = std::mem::take(&mut self.m.data);
        let finished = self.m.poll();
        changed |= !finished.is_empty() || self.m.data != before;
        for job in &finished {
            self.on_finished(job, window, cx);
        }
        let mut i = 0;
        let mut ready = Vec::new();
        while i < self.batches.len() {
            if self.batches[i]
                .ids
                .iter()
                .all(|id| self.m.ended.contains_key(id))
            {
                ready.push(self.batches.remove(i));
            } else {
                i += 1;
            }
        }
        for batch in ready {
            let jobs = batch
                .ids
                .iter()
                .filter_map(|id| self.m.ended.get(id).cloned())
                .collect();
            (batch.then)(self, jobs, window, cx);
            changed = true;
        }
        // Running timers move once a second (a tick is 60 ms while a job runs); anything the job
        // reports redraws at once through the comparison above, and an idle window not at all.
        self.ticks = self.ticks.wrapping_add(1);
        if self.m.data["jobs"].as_array().is_some_and(|j| {
            j.iter()
                .any(|j| matches!(j["state"].as_str(), Some("queued" | "running")))
        }) && self.ticks % 16 == 0
        {
            changed = true;
        }
        if self.selected.is_none_or(|id| self.m.server(id).is_none()) {
            self.selected = self.m.servers().first().and_then(|s| s["id"].as_u64());
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// With "Follow" on, the log of the open server is asked for again every three seconds,
    /// never two at once.
    fn follow_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        if TABS[self.tab] != "logs"
            || !self.log_follow.contains(&id)
            || self.m.is_busy(id, "logs")
            || self
                .log_follow_at
                .is_some_and(|t| t.elapsed() < Duration::from_secs(3))
        {
            return;
        }
        let Some(r) = self.m.result(id, "logs").cloned() else {
            return;
        };
        let unit = self
            .log_inputs
            .get(&id)
            .map(|(unit, _)| unit.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        self.log_follow_at = Some(std::time::Instant::now());
        self.act(
            id,
            "logs",
            json!({
                "priority": s_of(&r, "priority"), "since": s_of(&r, "since"),
                "lines": 500, "unit": unit
            }),
            window,
            cx,
        );
    }

    /// While the monitoring tab is open, one reading every two seconds, never two at once and
    /// not while another job of this server is running.
    fn poll_metrics(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        if TABS[self.tab] != "monitor"
            || self.monitor_paused
            || self.m.any_busy(id)
            || self.m.failed(id, "metrics").is_some()
            || self
                .last_metrics
                .is_some_and(|t| t.elapsed() < Duration::from_secs(self.monitor_every()))
        {
            return;
        }
        self.last_metrics = Some(std::time::Instant::now());
        self.act(id, "metrics", json!({}), window, cx);
    }

    /// Once a server has answered its first check, every tab that only reads is filled at once,
    /// so that opening one later shows it without waiting.
    fn preload_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.no_preload {
            return;
        }
        let Some(id) = self.selected.filter(|_| self.signed_in) else {
            return;
        };
        if self.preload.contains(&id) {
            if PRELOAD
                .iter()
                .all(|(action, _)| PRELOAD_LATER.contains(action) || !self.m.is_busy(id, action))
            {
                self.preload.remove(&id);
                cx.notify();
            }
            return;
        }
        let ready = self
            .m
            .server(id)
            .is_some_and(|s| s["state"] == "ok" && s["checked"].as_u64().unwrap_or(0) > 0);
        if !ready || !self.preloaded.insert(id) {
            return;
        }
        for (action, _) in PRELOAD {
            if self.m.result(id, action).is_none() && !self.m.is_busy(id, action) {
                self.auto.insert((id, action));
                let params = if action == "logs" {
                    json!({"priority": "err", "since": "1d", "lines": 300})
                } else {
                    json!({})
                };
                self.act(id, action, params, window, cx);
            }
        }
        self.preload.insert(id);
        self.m.poll();
        cx.notify();
    }

    /// Shown in place of a tab while the server is read for the first time.
    fn loading_card(&self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let waiting: Vec<String> = PRELOAD
            .iter()
            .filter(|(action, _)| !PRELOAD_LATER.contains(action))
            .filter(|(action, _)| !self.preload.contains(&id) || self.m.is_busy(id, action))
            .map(|(_, name)| self.tr(name))
            .collect();
        // The first check is one step of its own.
        let total = PRELOAD.len() - PRELOAD_LATER.len() + 1;
        let done = if self.preload.contains(&id) {
            total - waiting.len()
        } else {
            0
        };
        let share = done as f32 / total as f32;
        let body = vec![
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(self.tr("plTitle"))
                .into_any_element(),
            ui::meter(cx, share.max(0.03), cx.theme().primary).into_any_element(),
            ui::muted(cx, format!("{done} / {total} · {}", waiting.join(", "))).into_any_element(),
            ui::row()
                .child(
                    crate::ui::pill("preload-skip")
                        .cursor_pointer()
                        .small()
                        .label(self.tr("plSkip"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.preload.remove(&id);
                            this.preloaded.insert(id);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        ];
        ui::card(cx, None, body).into_any_element()
    }

    /// The background check: a server not looked at for the chosen time is checked again.
    fn auto_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let minutes = u64::from(self.prefs.notify_minutes);
        if minutes == 0 || !self.signed_in {
            return;
        }
        let now = state::now();
        if now.saturating_sub(self.site_auto) >= minutes * 60 {
            self.site_auto = now;
            self.check_sites();
        }
        let due: Vec<u64> = self
            .m
            .servers()
            .iter()
            .filter(|s| s["state"] == "ok" && s["checked"].as_u64().unwrap_or(0) > 0)
            .filter_map(|s| s["id"].as_u64())
            .filter(|id| {
                let seen = self
                    .m
                    .server(*id)
                    .and_then(|s| s["checked"].as_u64())
                    .unwrap_or(0)
                    .max(self.auto_tried.get(id).copied().unwrap_or(0));
                now.saturating_sub(seen) >= minutes * 60 && !self.m.any_busy(*id)
            })
            .collect();
        for id in due {
            self.auto_tried.insert(id, now);
            self.act(id, "overview", json!({}), window, cx);
        }
    }

    /// Looks at every watched site on a thread of its own; what got worse is queued as an alert.
    pub fn check_sites(&mut self) {
        if self.sites.is_empty() || self.site_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let urls = self.sites.clone();
        let (results, rev, busy, alerts) = (
            self.site_results.clone(),
            self.site_rev.clone(),
            self.site_busy.clone(),
            self.site_alerts.clone(),
        );
        std::thread::spawn(move || {
            for url in urls {
                let now = tw_client::sites::check(&url);
                let before = results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&url)
                    .cloned();
                // Only a turn for the worse is an alert, and only against an earlier look.
                if let Some(before) = before {
                    let mut queue = alerts.lock().unwrap_or_else(|e| e.into_inner());
                    if before.up() && !now.up() {
                        queue.push(("down", url.clone(), 0));
                    }
                    if let Some(d) = now.cert_days.filter(|d| *d <= 14)
                        && before.cert_days.is_none_or(|b| b > 14)
                    {
                        queue.push(("cert", url.clone(), d));
                    }
                }
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(url, now);
                rev.fetch_add(1, Ordering::SeqCst);
            }
            busy.store(false, Ordering::SeqCst);
        });
    }

    fn announce_sites(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let queued: Vec<_> =
            std::mem::take(&mut *self.site_alerts.lock().unwrap_or_else(|e| e.into_inner()));
        for (kind, url, n) in queued {
            let text = if kind == "down" {
                self.trf("siteAlertDown", &[("url", url)])
            } else {
                self.trf("siteAlertCert", &[("url", url), ("n", n.to_string())])
            };
            self.toast(NotificationType::Warning, text.clone(), window, cx);
            if self.prefs.notify_minutes > 0 && !self.prefs.quiet_notices {
                notify::system("HostTuner", &text);
            }
        }
    }

    /// What a finished check found that is worse than before: a toast, and a notification of
    /// the system when the person asked for them.
    fn announce(&mut self, job: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(server) = job["server"].as_u64() else {
            return;
        };
        let name = self.m.name(server);
        for a in job["result"]["alerts"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            let (a1, b1) = (a["a"].as_i64().unwrap_or(0), a["b"].as_i64().unwrap_or(0));
            let text = match a["kind"].as_str() {
                Some("score") => self.trf(
                    "alertScore",
                    &[("a", a1.to_string()), ("b", b1.to_string())],
                ),
                Some("problems") => self.trf("alertProblems", &[("n", (b1 - a1).to_string())]),
                Some("failed") => self.trf("alertFailed", &[("name", s_of(&a, "name"))]),
                Some("cert") => self.trf(
                    "alertCert",
                    &[("name", s_of(&a, "name")), ("n", a1.to_string())],
                ),
                Some("reboot") => self.tr("alertReboot"),
                _ => continue,
            };
            self.toast(
                NotificationType::Warning,
                format!("{name}: {text}"),
                window,
                cx,
            );
            if self.prefs.notify_minutes > 0 && !self.prefs.quiet_notices {
                notify::system(&name, &text);
            }
        }
    }

    fn on_finished(&mut self, job: &Value, window: &mut Window, cx: &mut Context<Self>) {
        if job["action"] == "overview" && job["state"] == "done" {
            self.announce(job, window, cx);
        }
        if job["action"] == "metrics" {
            if job["state"] == "done"
                && let Some(server) = job["server"].as_u64()
            {
                self.series.entry(server).or_default().push(&job["result"]);
            }
            // One reading every two seconds must not pile up.
            if let Some(id) = job["id"].as_u64() {
                self.m.ended.remove(&id);
            }
            return;
        }
        if job["state"] != "failed" {
            return;
        }
        let Some(server) = job["server"].as_u64() else {
            return;
        };
        match job["kind"].as_str() {
            Some("hostkey")
                if job["fingerprints"]
                    .as_array()
                    .is_some_and(|f| !f.is_empty()) =>
            {
                self.ask_host_key(server, job, window, cx);
            }
            Some("hostkey-changed") => {
                let text = format!("{}: {}", self.m.name(server), self.tr("hostChanged"));
                self.error(text, window, cx);
            }
            _ => {}
        }
    }

    fn ask_host_key(
        &mut self,
        server: u64,
        job: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fingerprints: Vec<String> = job["fingerprints"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|f| f.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let key = format!("{server}:{}", fingerprints.join(","));
        if !self.host_asked.insert(key.clone()) {
            return;
        }
        // The server of the pictures is the container itself.
        #[cfg(feature = "shots")]
        if self.m.app.trust(server, &fingerprints).is_ok() {
            self.act(server, "overview", json!({}), window, cx);
            return;
        }
        let blocks = vec![
            Block::Text(self.trf("hostText", &[("name", self.m.name(server))])),
            Block::Pre(fingerprints.join("\n")),
        ];
        let done: Done =
            Box::new(
                move |twc, _, window, cx| match twc.m.app.trust(server, &fingerprints) {
                    Ok(()) => twc.act(server, "overview", json!({}), window, cx),
                    Err(e) => twc.error(e, window, cx),
                },
            );
        let title = self.tr("hostTitle");
        let ok = self.tr("trust");
        Panel::open(
            self,
            title,
            blocks,
            &[],
            Some(ok),
            false,
            Some(done),
            window,
            cx,
        );
    }

    /// Starts an action on servers. `then` runs when every one of its jobs has ended.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        action: &str,
        ids: &[u64],
        params: Value,
        consent: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Option<Cont>,
    ) {
        match self.m.start(action, ids, params, consent) {
            Ok(jobs) => {
                if let Some(then) = then {
                    self.batches.push(Batch { ids: jobs, then });
                }
            }
            Err(error) => {
                let text = error_text(self.m.lang, &error);
                self.error(text, window, cx);
            }
        }
        cx.notify();
    }

    pub fn act(
        &mut self,
        id: u64,
        action: &str,
        params: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(action, &[id], params, &[], window, cx, None);
    }

    /// Saves the form of a server; the new server is checked at once.
    pub fn save_server(
        &mut self,
        request: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = self
            .m
            .app
            .put_server(request)
            .map_err(|e| error_text(self.m.lang, &e))?;
        if let Some(old) = request["id"].as_u64() {
            let changed = self.m.server(old).is_some_and(|s| {
                let host = request["host"].as_str().unwrap_or_default().trim();
                let user = request["user"].as_str().unwrap_or_default().trim();
                s["host"] != host || s["user"] != user
            });
            if changed {
                self.m.forget(old);
                self.terminals.remove(&old);
            }
        }
        self.m.overview.remove(&id);
        self.selected = Some(id);
        self.checked.clear();
        self.tab = 0;
        self.m.poll();
        self.act(id, "overview", json!({}), window, cx);
        Ok(())
    }

    /// Asks for typed words, then runs `done`.
    #[allow(clippy::too_many_arguments)]
    pub fn consent(
        &mut self,
        words: &[&str],
        blocks: Vec<Block>,
        ids: &[u64],
        danger: bool,
        done: Done,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut all = vec![Block::Servers(
            ids.iter().map(|id| self.m.name(*id)).collect(),
        )];
        all.extend(blocks);
        let title = self.tr("confirmTitle");
        Panel::open(
            self,
            title,
            all,
            words,
            None,
            danger,
            Some(done),
            window,
            cx,
        );
    }

    fn update_label(&self) -> String {
        format!("{:?}", self.update.state())
    }

    /// What is being downloaded or installed, beside the bell.
    fn update_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (key, v) = match self.update.state() {
            updater::State::Loading(v) => ("updateLoading", v),
            updater::State::Installing(v) => ("updateInstalling", v),
            _ => return None,
        };
        Some(ui::chip(cx.theme().primary, self.trf(key, &[("v", v)])).into_any_element())
    }

    /// A newer version: said in a strip under the header, to take now or later.
    fn update_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.update.state();
        let version = state.newer()?.to_owned();
        if self.update_later.as_deref() == Some(version.as_str()) {
            return None;
        }
        let installable = matches!(state, updater::State::Ready { .. });
        let note = if installable {
            "updateReadyNote"
        } else if cfg!(target_os = "macos") {
            "updateBuildNote"
        } else {
            "updatePageNote"
        };
        let mut ground = cx.theme().primary;
        ground.a = 0.14;
        let put_off = version.clone();
        Some(
            h_flex()
                .w_full()
                .gap_3()
                .px_3()
                .py_1p5()
                .items_center()
                .bg(ground)
                .child(ui::icon("circle-arrow-up", 18., cx.theme().primary))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(cx.theme().foreground)
                                .child(self.trf("updateNew", &[("v", version)])),
                        )
                        .child(ui::muted(cx, self.tr(note)).text_xs()),
                )
                .child(
                    crate::ui::pill("update-now")
                        .cursor_pointer()
                        .outline()
                        .small()
                        .label(self.tr("updateNow"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.install_update(window, cx)),
                        ),
                )
                .child(
                    crate::ui::pill("update-later")
                        .cursor_pointer()
                        .ghost()
                        .small()
                        .label(self.tr("updateLater"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_later = Some(put_off.clone());
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub fn install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.update.state(), updater::State::Ready { .. }) {
            cx.open_url(&format!("{}/releases/latest", menus::PROJECT));
            return;
        }
        let busy = self.m.data["jobs"].as_array().is_some_and(|j| {
            j.iter()
                .any(|j| matches!(j["state"].as_str(), Some("queued" | "running")))
        });
        if busy {
            let text = self.tr("updateBusy");
            self.toast(NotificationType::Warning, text, window, cx);
            return;
        }
        self.update.install();
        cx.notify();
    }

    /// The thin strip at the bottom, as in Zed: how many servers, what is running now.
    fn status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let jobs = self.m.data["jobs"].as_array().cloned().unwrap_or_default();
        let running = jobs
            .iter()
            .filter(|j| matches!(j["state"].as_str(), Some("queued" | "running")))
            .count();
        let servers = self.m.servers().len();
        let live = if running > 0 {
            cx.theme().warning
        } else {
            cx.theme().success
        };
        h_flex()
            .gap_4()
            .px_4()
            .py_1()
            .items_center()
            .text_xs()
            .bg(cx.theme().sidebar)
            .border_t_1()
            .border_color(cx.theme().border.opacity(0.55))
            .text_color(cx.theme().muted_foreground)
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(div().size(px(6.)).rounded_full().bg(live))
                    .child(if running > 0 {
                        format!("{} {running}", self.tr("jobsRunning"))
                    } else {
                        self.tr("ready")
                    }),
            )
            .child(format!("{} {servers}", self.tr("servers")))
            .when_some(
                self.selected.and_then(|id| self.m.server(id)).map(|s| {
                    let at = s["checked"].as_u64().unwrap_or(0);
                    let name = s["name"].as_str().unwrap_or_default();
                    if at == 0 {
                        name.to_owned()
                    } else {
                        format!("{name} · {}", tabs::stamp(at))
                    }
                }),
                |d, text| d.child(text),
            )
            .child(div().flex_1())
            .child(format!("HostTuner {}", env!("CARGO_PKG_VERSION")))
            .into_any_element()
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .gap_3()
            .px_4()
            .h(px(48.))
            .flex_none()
            .items_center()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.border.opacity(0.55))
            // The real icon of the application, then its name.
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .child(
                        gpui::img(self.app_icon.clone())
                            .size(px(26.))
                            .rounded(px(7.))
                            .flex_none(),
                    )
                    // Where the menu is in the window, its first item already says the name.
                    .when(self.menu_bar.is_none(), |d| {
                        d.child(
                            div()
                                .text_size(px(15.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child("HostTuner"),
                        )
                    }),
            )
            .when_some(self.menu_bar.clone(), |d, bar| d.child(bar))
            .child(div().flex_1())
            // Search and commands: the way to anywhere, written out where it can be seen.
            .child(
                h_flex()
                    .id("search")
                    .w(px(360.))
                    .max_w_full()
                    .h(px(32.))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.foreground.opacity(0.03))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.foreground.opacity(0.07)))
                    .on_click(cx.listener(|this, _, window, cx| this.palette(window, cx)))
                    .child(ui::icon("search", 14., theme.muted_foreground))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(self.tr("searchHint")),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .rounded_md()
                            .text_xs()
                            .bg(theme.foreground.opacity(0.07))
                            .text_color(theme.muted_foreground)
                            .child("⌘K"),
                    ),
            )
            .child(div().flex_1())
            .when_some(self.update_button(cx), |d, b| d.child(b))
            .child(
                crate::ui::pill("support")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(ui::icon("circle-dollar-sign", 16., cx.theme().success))
                    .tooltip(self.tr("supportNote"))
                    .on_click(|_, _, cx| cx.open_url(menus::SUPPORT)),
            )
            .child(self.notify_button(cx))
            .child(
                crate::ui::pill("fleet")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(ui::icon("layout-grid", 16., cx.theme().muted_foreground))
                    .tooltip(self.tr("fleet"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.command(Command::Fleet, window, cx)),
                    ),
            )
            .child(
                crate::ui::pill("settings")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(ui::icon("settings", 16., cx.theme().muted_foreground))
                    .tooltip(self.tr("settings"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_settings(0, cx))),
            )
            .child(
                crate::ui::pill("quit")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(ui::icon("log-out", 16., cx.theme().muted_foreground))
                    .tooltip(self.tr("quit"))
                    // Quitting is signing out: the next start asks for the password again.
                    .on_click(|_, _, cx| {
                        account::forget(&state::config_dir());
                        cx.quit()
                    }),
            )
            .into_any_element()
    }

    /// The bell: background checks. A menu with the choices, each said in words.
    fn notify_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.prefs.notify_minutes;
        let lang = self.m.lang;
        let owner = cx.entity();
        let (icon, key) = match current {
            15 => ("bell", "notify15"),
            60 => ("bell", "notify60"),
            360 => ("bell", "notify360"),
            _ => ("bell-off", "notifyOff"),
        };
        crate::ui::pill("notify")
            .cursor_pointer()
            .ghost()
            .small()
            .icon(ui::icon(icon, 14., cx.theme().foreground))
            .label(self.tr(key))
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.label(t(lang, "notifyTitle"));
                for (minutes, key) in [
                    (0, "notifyOff"),
                    (15, "notify15"),
                    (60, "notify60"),
                    (360, "notify360"),
                ] {
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(t(lang, key))
                            .checked(current == minutes)
                            .on_click(move |_, window, cx| {
                                owner.update(cx, |this, cx| {
                                    this.prefs.notify_minutes = minutes;
                                    this.prefs.save(&state::config_dir());
                                    if minutes > 0 {
                                        let hint = this.tr("notifyHint");
                                        this.toast(NotificationType::Info, hint, window, cx);
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu.separator().label(t(lang, "notifyWhat"))
            })
            .into_any_element()
    }

    /// Opens the box for a category's name.
    pub fn ask_category(
        &mut self,
        rename: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hint = self.tr("catName");
        let value = rename.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(value)
        });
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_category(window, cx);
            }
        })
        .detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        self.category_box = Some((rename, input));
        cx.notify();
    }

    /// Takes the servers of `~/.ssh/config` and of PuTTY's saved sessions that are not in the
    /// list yet.
    pub fn import_ssh_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap_or_default();
        let home_dir = std::path::Path::new(&home);
        let mut found = std::fs::read_to_string(home_dir.join(".ssh/config"))
            .map(|text| tw_client::sshconfig::parse(&text, &home))
            .unwrap_or_default();
        if let Ok(dir) = std::fs::read_dir(home_dir.join(".putty/sessions")) {
            for file in dir.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if let Some(e) = std::fs::read_to_string(file.path())
                    .ok()
                    .and_then(|text| tw_client::sshconfig::parse_putty(&name, &text))
                {
                    found.push(e);
                }
            }
        }
        if found.is_empty() {
            let message = self.tr("importNone");
            self.toast(NotificationType::Warning, message, window, cx);
            return;
        }
        let (mut added, mut skipped) = (0, 0);
        for e in found {
            let known = self.m.servers().iter().any(|s| {
                s["host"].as_str() == Some(e.host.as_str())
                    && (e.user.is_empty() || s["user"].as_str() == Some(e.user.as_str()))
            });
            if known || e.jump || e.user.is_empty() {
                skipped += 1;
                continue;
            }
            let request = json!({
                "name": e.name, "host": e.host, "user": e.user,
                "port": e.port.map(|p| p.to_string()).unwrap_or_default(),
                "auth": if e.key_path.is_empty() { "agent" } else { "key" },
                "key_path": e.key_path, "password": "", "passphrase": "",
                "sudo_password": "", "group": "", "remember": false,
            });
            if self.m.app.put_server(&request).is_ok() {
                added += 1;
            } else {
                skipped += 1;
            }
        }
        self.m.poll();
        let message = self.trf(
            "importDone",
            &[("n", added.to_string()), ("m", skipped.to_string())],
        );
        self.toast(NotificationType::Success, message, window, cx);
        cx.notify();
    }

    fn save_category(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((rename, input)) = self.category_box.clone() else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        if !name.is_empty() {
            let done = match &rename {
                Some(old) => self.m.app.change_category(old, Some(&name)),
                None => self.m.app.add_category(&name),
            };
            self.category_done(done, window, cx);
        }
        self.category_box = None;
        cx.notify();
    }

    fn category_done(
        &mut self,
        done: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = done {
            let error = error_text(self.m.lang, &error);
            self.toast(NotificationType::Error, error, window, cx);
        }
        self.m.poll();
        cx.notify();
    }

    fn move_servers(
        &mut self,
        ids: &[u64],
        category: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = self.m.app.set_category(ids, category);
        // So that what was moved is seen where it went.
        self.folded.remove(category);
        self.category_done(done, window, cx);
    }

    /// One server line of the tree.
    fn server_row(
        &self,
        s: &Value,
        indent: bool,
        categories: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = s["id"].as_u64().unwrap_or_default();
        // A ticked server takes the other ticked ones with it.
        let moved: Vec<u64> = if self.checked.contains(&id) {
            self.checked.iter().copied().collect()
        } else {
            vec![id]
        };
        let carried = DraggedServers {
            ids: moved.clone(),
            label: if moved.len() > 1 {
                format!("{} {}", self.tr("servers"), moved.len())
            } else {
                s["name"].as_str().unwrap_or_default().to_owned()
            },
        };
        let (owner, lang) = (cx.entity(), self.m.lang);
        let group = s["group"].as_str().unwrap_or_default().to_owned();
        let categories = categories.to_vec();
        let menu = ui::icon_button(cx, ("move", id), "ellipsis", self.tr("catMove"), false)
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.label(t(lang, "catMove"));
                for name in categories.iter().map(String::as_str).chain([""]) {
                    let (owner, moved, target) = (owner.clone(), moved.clone(), name.to_owned());
                    let label = if name.is_empty() {
                        t(lang, "catNone")
                    } else {
                        name.to_owned()
                    };
                    menu = menu.item(PopupMenuItem::new(label).checked(group == name).on_click(
                        move |_, window, cx| {
                            owner.update(cx, |this, cx| {
                                this.move_servers(&moved, &target, window, cx)
                            });
                        },
                    ));
                }
                menu
            });
        let active = self.selected == Some(id) && self.checked.len() < 2;
        let state = if self.m.any_busy(id) {
            "busy"
        } else {
            s["state"].as_str().unwrap_or("")
        };
        let dot = match state {
            "busy" => cx.theme().warning,
            "ok" => cx.theme().success,
            "error" | "hostkey" => cx.theme().danger,
            _ => cx.theme().muted_foreground,
        };
        let chips = summary_chips(s, self.m.lang, cx);
        let address = format!(
            "{}@{}",
            s["user"].as_str().unwrap_or_default(),
            s["host"].as_str().unwrap_or_default()
        );
        let select = self.select_mode || !self.checked.is_empty();
        let ticked = self.checked.contains(&id);
        let theme = cx.theme().clone();
        let name = s["name"].as_str().unwrap_or_default().to_owned();
        h_flex()
            .id(("server", id))
            .group("server-row")
            .w_full()
            .relative()
            .gap_2()
            .px_2p5()
            .py_2()
            .when(indent, |d| d.ml_2())
            .rounded_xl()
            .items_center()
            .cursor_pointer()
            .border_1()
            .when(active, |d| {
                d.bg(theme.primary.opacity(0.16))
                    .border_color(theme.primary.opacity(0.6))
                    .child(ui::selected_bar(theme.primary))
            })
            .when(!active, |d| {
                d.bg(theme.foreground.opacity(0.03))
                    .border_color(gpui::transparent_black())
                    .hover(|d| d.bg(theme.foreground.opacity(0.07)))
            })
            .on_drag(carried, |carried, _, _, cx| cx.new(|_| carried.clone()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(id);
                this.prefs.last_server = id;
                this.prefs.save(&state::config_dir());
                this.fleet = None;
                this.checked.clear();
                cx.notify();
            }))
            .when(select, |d| {
                d.child(
                    Checkbox::new(("check", id))
                        .cursor_pointer()
                        .checked(ticked)
                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                            if *on {
                                this.checked.insert(id);
                            } else {
                                this.checked.remove(&id);
                            }
                            cx.notify();
                        })),
                )
            })
            .child(div().size(px(8.)).rounded_full().bg(dot).flex_none())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .truncate()
                            .text_color(theme.foreground)
                            .child(name),
                    )
                    .child(ui::muted(cx, address).text_xs().truncate())
                    .when(!chips.is_empty(), |d| {
                        d.child(
                            h_flex().gap_1().pt_1p5().children(
                                chips.iter().map(|(name, color, text)| {
                                    ui::stat(name, *color, text.clone())
                                }),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .opacity(0.)
                    .group_hover("server-row", |d| d.opacity(1.))
                    .child(menu),
            )
            .into_any_element()
    }

    /// The servers as a tree: groups that fold, and the servers without a group below them.
    fn sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let servers: Vec<Value> = self.m.servers().to_vec();
        let groups = self.m.app.categories();
        let all_ids: Vec<u64> = servers.iter().filter_map(|s| s["id"].as_u64()).collect();

        let mut list = v_flex().gap_2();
        for g in &groups {
            let g = g.clone();
            let members: Vec<&Value> = servers
                .iter()
                .filter(|s| s["group"] == g.as_str())
                .collect();
            let ids: Vec<u64> = members.iter().filter_map(|s| s["id"].as_u64()).collect();
            let folded = self.folded.contains(&g);
            let whole = !ids.is_empty() && ids.iter().all(|id| self.checked.contains(id));
            let name = g.clone();
            let name2 = g.clone();
            let (renamed, removed, target) = (g.clone(), g.clone(), g.clone());
            let select_on = self.select_mode || !self.checked.is_empty();
            let header = h_flex()
                .id(gpui::SharedString::from(format!("group-{g}")))
                .group("group-head")
                .gap_2()
                .px_2()
                .py_1p5()
                .rounded_lg()
                .items_center()
                .cursor_pointer()
                .hover(|d| d.bg(cx.theme().list_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.folded.remove(&name) {
                        this.folded.insert(name.clone());
                    }
                    this.fold_turns += 1;
                    cx.notify();
                }))
                .child(ui::icon(
                    if folded {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    14.,
                    cx.theme().muted_foreground,
                ))
                .child(ui::icon(
                    if folded { "folder" } else { "folder-open" },
                    15.,
                    cx.theme().primary,
                ))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(cx.theme().foreground)
                                .child(g.clone()),
                        )
                        .child(
                            div()
                                .h(px(18.))
                                .min_w(px(18.))
                                .px_1p5()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .text_size(px(11.))
                                .bg(cx.theme().muted_foreground.opacity(0.15))
                                .text_color(cx.theme().muted_foreground)
                                .child(ids.len().to_string()),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .opacity(0.)
                        .group_hover("group-head", |d| d.opacity(1.))
                        .child(
                            ui::icon_button(
                                cx,
                                gpui::SharedString::from(format!("gedit-{g}")),
                                "pencil",
                                self.tr("catRename"),
                                false,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.ask_category(Some(renamed.clone()), window, cx);
                                },
                            )),
                        )
                        .child(
                            ui::icon_button(
                                cx,
                                gpui::SharedString::from(format!("gdel-{g}")),
                                "trash-2",
                                self.tr("catDelete"),
                                false,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    let done = this.m.app.change_category(&removed, None);
                                    this.category_done(done, window, cx);
                                },
                            )),
                        ),
                )
                .when(select_on, |d| {
                    d.child(
                        Checkbox::new(gpui::SharedString::from(format!("gcheck-{g}")))
                            .cursor_pointer()
                            .checked(whole)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                for s in this.m.servers() {
                                    if s["group"] == name2.as_str()
                                        && let Some(id) = s["id"].as_u64()
                                    {
                                        if *on {
                                            this.checked.insert(id);
                                        } else {
                                            this.checked.remove(&id);
                                        }
                                    }
                                }
                                cx.notify();
                            })),
                    )
                });
            let mut block = v_flex()
                .id(gpui::SharedString::from(format!("gblock-{g}")))
                .w_full()
                .gap_px()
                .rounded_sm()
                .drag_over::<DraggedServers>(|style, _, _, cx| style.bg(cx.theme().list_active))
                .on_drop(
                    cx.listener(move |this, carried: &DraggedServers, window, cx| {
                        this.move_servers(&carried.ids, &target, window, cx);
                    }),
                )
                .child(header);
            if !folded {
                if members.is_empty() {
                    block = block.child(ui::muted(cx, self.tr("catDrop")).text_xs().pl_5().py_1());
                }
                let mut rows = v_flex().w_full().gap_px();
                for s in members {
                    rows = rows.child(self.server_row(s, true, &groups, cx));
                }
                // The folder's servers slide down into place each time it is opened.
                block = block.child(rows.with_animation(
                    gpui::SharedString::from(format!("fold-{g}-{}", self.fold_turns)),
                    Animation::new(Duration::from_millis(200)).with_easing(gpui::ease_out_quint()),
                    |d, t| d.opacity(t).mt(px(-8. * (1. - t))),
                ));
            }
            list = list.child(block);
        }
        let mut loose = v_flex()
            .id("gblock-none")
            .w_full()
            .gap_px()
            .rounded_sm()
            .drag_over::<DraggedServers>(|style, _, _, cx| style.bg(cx.theme().list_active))
            .on_drop(cx.listener(|this, carried: &DraggedServers, window, cx| {
                this.move_servers(&carried.ids, "", window, cx);
            }));
        if !groups.is_empty() {
            loose = loose.child(
                div()
                    .px_2()
                    .py_1p5()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(cx.theme().muted_foreground)
                    .child(self.tr("catNone")),
            );
        }
        for s in servers
            .iter()
            .filter(|s| s["group"].as_str().is_none_or(str::is_empty))
        {
            loose = loose.child(self.server_row(s, false, &groups, cx));
        }
        list = list.child(loose);
        if servers.is_empty() {
            list = list.child(ui::muted(cx, self.tr("noServers")));
        }

        v_flex()
            .id("sidebar")
            .cursor_default()
            .w(px(match self.prefs.sidebar_width {
                0 => SIDEBAR,
                w => w as f32,
            }))
            .bg(cx.theme().sidebar)
            .flex_none()
            .h_full()
            .gap_1()
            .p_2()
            .overflow_y_scrollbar()
            .child(
                h_flex()
                    .gap_2()
                    .px_2()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(self.tr("servers").to_uppercase()),
                    )
                    .child(div().flex_1())
                    .child(
                        ui::icon_button(
                            cx,
                            "select-mode",
                            "list-checks",
                            self.tr("selectServers"),
                            self.select_mode,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_mode = !this.select_mode;
                            if !this.select_mode {
                                this.checked.clear();
                            } else {
                                for id in &all_ids {
                                    this.checked.remove(id);
                                }
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        ui::icon_button(cx, "import-ssh", "download", self.tr("importSsh"), false)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.import_ssh_config(window, cx)
                            })),
                    )
                    .child(
                        ui::icon_button(
                            cx,
                            "add-category",
                            "folder-plus",
                            self.tr("catNew"),
                            false,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.ask_category(None, window, cx)),
                        ),
                    )
                    .child(
                        ui::icon_button(cx, "add-server", "plus", self.tr("addServer"), false)
                            .on_click(cx.listener(|this, _, window, cx| {
                                ServerForm::open(this, None, window, cx)
                            })),
                    ),
            )
            .when_some(self.category_box.clone(), |d, (rename, input)| {
                let theme = cx.theme().clone();
                d.child(
                    v_flex()
                        .w_full()
                        .gap_3()
                        .p_3()
                        .my_2()
                        .rounded_xl()
                        .bg(theme.foreground.opacity(0.04))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(ui::icon("folder-plus", 16., theme.primary))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(self.tr(if rename.is_some() {
                                            "catRename"
                                        } else {
                                            "catNew"
                                        })),
                                ),
                        )
                        .child(div().w_full().child(Input::new(&input)))
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .justify_end()
                                .child(
                                    crate::ui::pill("category-cancel")
                                        .cursor_pointer()
                                        .ghost()
                                        .label(self.tr("cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.category_box = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    crate::ui::pill("category-save")
                                        .cursor_pointer()
                                        .outline()
                                        .label(self.tr("catCreate"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_category(window, cx)
                                        })),
                                ),
                        ),
                )
            })
            // Room on the right for the scrollbar, which is drawn over the list.
            .child(list.pr_2())
            .into_any_element()
    }

    /// Changes waiting for confirmation from a new connection, each with its countdown.
    fn pending_banners(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let list: Vec<Value> = self.m.pending().to_vec();
        let now = self.m.now();
        let mut out = Vec::new();
        for p in &list {
            let (Some(server), Some(change), Some(kind)) =
                (p["server"].as_u64(), p["id"].as_str(), p["kind"].as_str())
            else {
                continue;
            };
            let left = p["deadline"].as_u64().unwrap_or(0).saturating_sub(now);
            let what = p["what"].as_str().unwrap_or_default();
            let action = if kind == "fix" {
                "fix-confirm"
            } else {
                "net-confirm"
            };
            let busy = self.m.is_busy(server, action);
            let one = vec![p.clone()];
            let (kind_a, change_a) = (kind.to_owned(), change.to_owned());
            out.push(
                h_flex()
                    .gap_3()
                    .p_3()
                    .items_center()
                    .rounded_xl()
                    .bg(cx.theme().warning.opacity(0.10))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(cx.theme().warning)
                            .child(format!("{}:{:02}", left / 60, left % 60)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .child(format!(
                                        "{} — {}",
                                        self.m.name(server),
                                        self.trf("pending", &[("what", what.to_owned())])
                                    )),
                            )
                            .child(ui::muted(cx, self.tr("pendingHint"))),
                    )
                    .child(
                        crate::ui::pill(("confirm", server))
                            .cursor_pointer()
                            .outline()
                            .label(self.tr("confirmAccess"))
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_pending(one.clone(), window, cx)
                            })),
                    )
                    .child(
                        crate::ui::pill(("rollback", server))
                            .cursor_pointer()
                            .danger()
                            .label(self.tr("rollback"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.rollback(server, &kind_a, &change_a, window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        if list.len() > 1 {
            out.push(
                crate::ui::pill("confirm-all")
                    .cursor_pointer()
                    .label(self.tr("confirmAll"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm_pending(list.clone(), window, cx)
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    fn confirm_pending(&mut self, list: Vec<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = {
            let mut v: Vec<u64> = list.iter().filter_map(|p| p["server"].as_u64()).collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        let blocks = vec![Block::Text(self.tr("pendingHint"))];
        let done: Done = Box::new(move |twc, words, window, cx| {
            for p in &list {
                let (Some(server), Some(change), Some(kind)) =
                    (p["server"].as_u64(), p["id"].as_str(), p["kind"].as_str())
                else {
                    continue;
                };
                let action = if kind == "fix" {
                    "fix-confirm"
                } else {
                    "net-confirm"
                };
                let net = kind != "fix";
                let then: Cont = Box::new(move |twc, jobs, window, cx| {
                    let Some(job) = jobs.first() else { return };
                    if job["state"] == "done" {
                        if net {
                            twc.m.form(server).needs_confirm = false;
                        }
                        let text = format!("{}: {}", twc.m.name(server), outcome(job));
                        twc.toast(NotificationType::Success, text, window, cx);
                    }
                });
                twc.run(
                    action,
                    &[server],
                    json!({"id": change}),
                    &words,
                    window,
                    cx,
                    Some(then),
                );
            }
        });
        self.consent(&["ACCESS OK"], blocks, &ids, false, done, window, cx);
    }

    /// Undoes one change after the word `ROLLBACK`.
    pub fn rollback(
        &mut self,
        server: u64,
        kind: &str,
        change: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (action, change) = (
            if kind == "fix" {
                "fix-rollback"
            } else {
                "rollback"
            },
            change.to_owned(),
        );
        let blocks = vec![Block::Pre(change.clone())];
        let done: Done = Box::new(move |twc, words, window, cx| {
            let id = change.clone();
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                let Some(job) = jobs.first() else { return };
                if job["state"] != "done" {
                    return;
                }
                twc.toast(NotificationType::Success, outcome(job), window, cx);
                let form = twc.m.form(server);
                if form.applied.as_deref() == Some(id.as_str()) {
                    form.needs_confirm = false;
                    form.applied = None;
                    form.measured_after = false;
                    form.finished = true;
                }
                if twc.m.result(server, "history").is_some() {
                    twc.act(server, "history", json!({}), window, cx);
                }
            });
            twc.run(
                action,
                &[server],
                json!({"id": change}),
                &words,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(&["ROLLBACK"], blocks, &[server], true, done, window, cx);
    }

    fn main_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.m.servers().is_empty() {
            return v_flex()
                .gap_3()
                .p_6()
                .child(ui::heading(cx, self.tr("noServers")))
                .child(ui::text(cx, self.tr("addFirst")))
                .child(
                    div().child(
                        crate::ui::pill("add-first")
                            .cursor_pointer()
                            .outline()
                            .label(self.tr("add"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                ServerForm::open(this, None, window, cx)
                            })),
                    ),
                )
                .into_any_element();
        }
        let mut body = v_flex().gap_3().px_4().py_3().w_full().min_w_0();
        for banner in self.pending_banners(cx) {
            body = body.child(banner);
        }
        if self.checked.len() > 1 {
            return body.children(self.bulk_view(window, cx)).into_any_element();
        }
        if self.fleet == Some(self.selected) && self.checked.len() <= 1 {
            return body.children(self.fleet_view(cx)).into_any_element();
        }
        if self.checked.len() == 1 {
            self.selected = self.checked.iter().next().copied();
        }
        let Some(server) = self.selected.and_then(|id| self.m.server(id)).cloned() else {
            return body.into_any_element();
        };
        let id = server["id"].as_u64().unwrap_or_default();
        let probe = ["os", "arch"]
            .iter()
            .filter_map(|k| server["probe"][k].as_str())
            .collect::<Vec<_>>();
        let subtitle = std::iter::once(format!(
            "{}@{}",
            server["user"].as_str().unwrap_or_default(),
            server["host"].as_str().unwrap_or_default()
        ))
        .chain(probe.into_iter().map(str::to_owned))
        .collect::<Vec<_>>()
        .join(" · ");
        let head = h_flex()
            .gap_2()
            .items_center()
            .child(ui::page_title(
                cx,
                server["name"].as_str().unwrap_or_default().to_owned(),
                subtitle,
            ))
            .child(div().flex_1())
            .child({
                let s = server.clone();
                crate::ui::pill("edit-server")
                    .cursor_pointer()
                    .small()
                    .label(self.tr("edit"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        ServerForm::open(this, Some(&s), window, cx)
                    }))
            })
            .child(
                crate::ui::pill("remove-server")
                    .cursor_pointer()
                    .small()
                    .danger()
                    .label(self.tr("remove"))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.confirm_remove(id, window, cx)),
                    ),
            );
        body = body.child(head);
        let state = server["state"].as_str().unwrap_or_default();
        let overview_failed = self.tab == 0 && self.m.state_of(id, "overview") == "failed";
        if matches!(state, "error" | "hostkey") && !overview_failed {
            let message = error_text(self.m.lang, server["message"].as_str().unwrap_or_default());
            body = body.child(ui::banner(cx, message, true));
        }
        // Reading is safe, so a tab fills itself the first time it is opened.
        let auto = match TABS[self.tab] {
            "overview" if server["checked"].as_u64().unwrap_or(0) == 0 => Some("overview"),
            "security" => Some("fixes"),
            "containers" => Some("docker"),
            "history" => Some("history"),
            "services" => Some("services"),
            "programs" => Some("programs"),
            "logs" => Some("logs"),
            "access" => Some("access"),
            "disk" => Some("disk"),
            "backup" => Some("backup"),
            "files" => Some("files"),
            "kernel" => Some("kernel-state"),
            "alerts" => Some("alerts"),
            "processes" => Some("system"),
            "schedule" => Some("schedule"),
            "web" => Some("web"),
            _ => None,
        };
        if let Some(action) = auto
            && !matches!(state, "error" | "hostkey")
            && self.m.result(id, action).is_none()
            && !self.m.is_busy(id, action)
            && self.m.failed(id, action).is_none()
            && self.auto.insert((id, action))
        {
            let params = if action == "logs" {
                json!({"priority": "err", "since": "1d", "lines": 300})
            } else {
                json!({})
            };
            self.act(id, action, params, window, cx);
        }
        // The first opening of a server waits behind one bar, not tab by tab.
        let first = server["checked"].as_u64().unwrap_or(0) == 0 && self.m.is_busy(id, "overview");
        if first || self.preload.contains(&id) {
            return body.child(self.loading_card(id, cx)).into_any_element();
        }
        // A tab comes in softly: it fades up a few pixels once each time it is opened.
        let key = format!("tab-in-{}-{id}", self.tab);
        let content = v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .children(self.tab_content(&server, window, cx))
            .with_animation(
                gpui::SharedString::from(key),
                Animation::new(Duration::from_millis(240)).with_easing(gpui::ease_out_quint()),
                |d, t| d.opacity(0.2 + 0.8 * t).mt(px(12. * (1. - t))),
            );
        body.child(content).into_any_element()
    }

    /// The rail of tabs. Closed: icons only. Open: the names beside them, and the groups named.
    /// Each tab is a rounded tile that lightens under the pointer; the open one is tinted with the
    /// accent. The chevron at the top opens and closes the rail, and the choice is kept.
    fn nav(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let open = self.prefs.nav_open;
        let (closed_w, open_w) = (64., 208.);
        // Every icon has to fit without scrolling: the rows shrink with the window, down to a
        // size that is still easy to hit; below that the rail scrolls and says so with a fade.
        let count: usize = GROUPS.iter().map(|g| g.1.len()).sum();
        let gaps = GROUPS.len() as f32 * if open { 30. } else { 17. };
        let height = f32::from(window.viewport_size().height);
        let row = ((height - 150. - gaps) / count as f32).clamp(32., 44.);
        let overflows = row * count as f32 + gaps + 150. > height;
        let theme = cx.theme().clone();
        let mut column = v_flex()
            .id("nav")
            .size_full()
            .px_2()
            .pt_2()
            .gap_0p5()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border.opacity(0.55))
            .overflow_y_scrollbar();
        // Open and close.
        let toggle_tip = self.tr(if open { "navClose" } else { "navOpen" });
        column = column.child(
            h_flex()
                .w_full()
                .h(px(row))
                .flex_none()
                .when(open, |d| d.justify_end())
                .when(!open, |d| d.justify_center())
                .child(
                    crate::ui::pill("nav-toggle")
                        .cursor_pointer()
                        .ghost()
                        .small()
                        .icon(ui::icon(
                            if open {
                                "panel-left-close"
                            } else {
                                "panel-left-open"
                            },
                            17.,
                            theme.muted_foreground,
                        ))
                        .tooltip(toggle_tip)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.prefs.nav_open = !this.prefs.nav_open;
                            this.nav_moved = true;
                            this.prefs.save(&state::config_dir());
                            cx.notify();
                        })),
                ),
        );
        for (n, (group, tabs)) in GROUPS.iter().enumerate() {
            column = column.child(if open {
                div()
                    .px_3()
                    .pt(px(if n == 0 { 4. } else { 12. }))
                    .pb_1()
                    .text_size(px(10.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground.opacity(0.8))
                    .child(self.tr(group).to_uppercase())
            } else {
                div()
                    .mx_3()
                    .my_2()
                    .h(px(1.))
                    .bg(theme.border.opacity(if n == 0 { 0. } else { 0.7 }))
            });
            for tab in *tabs {
                let Some(index) = TABS.iter().position(|t| t == tab) else {
                    continue;
                };
                let (icon, _) = tabs::tab_look(tab);
                let active = self.tab == index;
                let label = self.tr(&format!("t_{tab}"));
                let tip = label.clone();
                let tint = if active {
                    theme.primary
                } else {
                    theme.muted_foreground
                };
                let item = h_flex()
                    .id(("nav-item", index))
                    .w_full()
                    .h(px(row - 4.))
                    .flex_none()
                    .gap_3()
                    .items_center()
                    .when(!open, |d| d.justify_center())
                    .when(open, |d| d.px_3())
                    .relative()
                    .rounded_xl()
                    .cursor_pointer()
                    .border_1()
                    .when(active, |d| {
                        d.bg(theme.primary.opacity(0.16))
                            .border_color(theme.primary.opacity(0.6))
                            .child(ui::selected_bar(theme.primary))
                    })
                    .when(!active, |d| {
                        d.border_color(gpui::transparent_black())
                            .hover(|d| d.bg(theme.foreground.opacity(0.07)))
                    })
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab = index;
                        cx.notify();
                    }))
                    .child(ui::icon(icon, 18., tint))
                    .when(open, |d| {
                        let moved = self.nav_moved;
                        d.child(
                            div()
                                .id(("nav-label", index))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(if active {
                                    gpui::FontWeight::MEDIUM
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .text_color(if active {
                                    theme.foreground
                                } else {
                                    theme.muted_foreground
                                })
                                .child(label)
                                .with_animation(
                                    ("nav-label-in", index),
                                    Animation::new(Duration::from_millis(if moved {
                                        260
                                    } else {
                                        1
                                    }))
                                    .with_easing(gpui::ease_out_quint()),
                                    |d, t| d.opacity(((t - 0.35) / 0.65).clamp(0., 1.)),
                                ),
                        )
                    });
                // The tile of the open tab lights up softly each time it moves.
                column = column.child(if active {
                    item.with_animation(
                        ("nav-on", index),
                        Animation::new(Duration::from_millis(220))
                            .with_easing(gpui::ease_out_quint()),
                        |d, t| d.opacity(0.35 + 0.65 * t),
                    )
                    .into_any_element()
                } else {
                    item.into_any_element()
                });
            }
        }
        // The rail is taller than the window: a quiet arrow at the foot says there is more.
        let hint = overflows.then(|| {
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(28.))
                .flex()
                .items_end()
                .justify_center()
                .pb_1()
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(theme.sidebar.opacity(0.), 0.),
                    gpui::linear_color_stop(theme.sidebar, 1.),
                ))
                .child(ui::icon("chevron-down", 14., theme.muted_foreground))
        });
        let frame = div()
            .id("nav-frame")
            .relative()
            .h_full()
            .flex_none()
            .child(column)
            .children(hint);
        // The width glides to the new one when the rail is opened or closed.
        if self.nav_moved {
            let (from, to) = if open {
                (closed_w, open_w)
            } else {
                (open_w, closed_w)
            };
            frame
                .with_animation(
                    ("nav-width", u64::from(open)),
                    Animation::new(Duration::from_millis(200)).with_easing(gpui::ease_out_quint()),
                    move |d, t| d.w(px(from + (to - from) * t)),
                )
                .into_any_element()
        } else {
            frame
                .w(px(if open { open_w } else { closed_w }))
                .into_any_element()
        }
    }

    fn confirm_remove(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let done: Done = Box::new(move |twc, _, _, cx| {
            if let Err(e) = twc.m.app.remove_server(id) {
                tracing_free_log(&e);
            }
            twc.m.forget(id);
            twc.terminals.remove(&id);
            twc.alert_forms.remove(&id);
            twc.selected = None;
            twc.checked.remove(&id);
            cx.notify();
        });
        let blocks = vec![Block::Text(self.tr("removeAsk"))];
        let title = self.tr("remove");
        Panel::open(
            self,
            title,
            blocks,
            &[],
            Some(self.tr("remove")),
            true,
            Some(done),
            window,
            cx,
        );
    }
}

fn tracing_free_log(error: &str) {
    eprintln!("htc: {error}");
}

/// The last line `ht` printed: what happened, without the question before it.
pub fn outcome(job: &Value) -> String {
    job["result"]["text"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .lines()
        .last()
        .unwrap_or_default()
        .to_owned()
}

/// `2 problems · 3 updates` for the list of servers.
/// The few facts shown under a server's name, each as a small coloured label.
fn summary_chips(server: &Value, lang: Lang, cx: &App) -> Vec<(&'static str, gpui::Hsla, String)> {
    let _ = lang;
    let s = &server["summary"];
    if s.is_null() {
        return Vec::new();
    }
    let theme = cx.theme();
    let mut out = Vec::new();
    let (p, w) = (
        s["problems"].as_u64().unwrap_or(0),
        s["warnings"].as_u64().unwrap_or(0),
    );
    if p > 0 {
        out.push(("circle-alert", theme.danger, p.to_string()));
    } else if w > 0 {
        out.push(("triangle-alert", theme.warning, w.to_string()));
    } else {
        out.push(("circle-check", theme.success, String::new()));
    }
    if let Some(n) = s["security"].as_u64().filter(|n| *n > 0) {
        out.push(("shield-alert", theme.danger, n.to_string()));
    } else if let Some(n) = s["updates"].as_u64().filter(|n| *n > 0) {
        out.push(("arrow-up", theme.warning, n.to_string()));
    }
    if s["reboot"] == true {
        out.push(("rotate-cw", theme.warning, String::new()));
    }
    // The same score as on the Overview, so the two never disagree.
    if let Some(points) = s["score"].as_i64() {
        let tint = match points {
            85.. => theme.success,
            60..=84 => theme.warning,
            _ => theme.danger,
        };
        out.insert(0, ("gauge", tint, points.to_string()));
    }
    out
}

impl Render for Twc {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.signed_in {
            let owner = cx.entity();
            let lang = self.m.lang;
            let welcome = self
                .welcome
                .get_or_insert_with(|| {
                    cx.new(|cx| welcome::Welcome::new(owner, lang, state::config_dir(), window, cx))
                })
                .clone();
            return v_flex()
                .size_full()
                .bg(cx.theme().background)
                .child(welcome)
                .into_any_element();
        }
        if self.term_full
            && TABS[self.tab] == "terminal"
            && self.checked.len() < 2
            && self.fleet.is_none()
            && let Some(id) = self.selected
            && self.m.server(id).is_some()
        {
            let panel = self.terminal_panel(id, true, window, cx);
            return div()
                .size_full()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(panel)
                .into_any_element();
        }
        let header = self.header(cx);
        let strip = self.update_strip(cx);
        let sidebar = self.sidebar(cx);
        let main = self.main_view(window, cx);
        // The tabs stand beside the list, only while one server is on screen.
        let one = !self.m.servers().is_empty()
            && self.checked.len() <= 1
            && self.fleet != Some(self.selected)
            && self.selected.is_some();
        let nav = one.then(|| self.nav(window, cx));
        // The edge of the list: drag to resize, double click for the usual width.
        let edge = div()
            .id("sidebar-edge")
            .w(px(5.))
            .h_full()
            .flex_none()
            .flex()
            .justify_center()
            .cursor_col_resize()
            .bg(cx.theme().sidebar)
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.edge_over = Some(*over);
                cx.notify();
            }))
            // A hair of border; under the pointer a quiet grip fades in, and out again.
            .child(div().w(px(1.)).h_full().bg(cx.theme().border))
            .when_some(
                self.edge_over.map(|over| over || self.resizing),
                |edge, shown| {
                    let grip = cx.theme().muted_foreground.opacity(0.55);
                    edge.relative().child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(1.))
                            .w(px(3.))
                            .rounded_full()
                            .bg(grip)
                            .with_animation(
                                ("sidebar-grip", u64::from(shown)),
                                Animation::new(Duration::from_millis(260)),
                                move |line, t| line.opacity(if shown { t } else { 1. - t }),
                            ),
                    )
                },
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    if event.click_count > 1 {
                        this.prefs.sidebar_width = 0;
                        this.prefs.save(&state::config_dir());
                    } else {
                        this.resizing = true;
                    }
                    cx.notify();
                }),
            );
        let status = self.status_bar(cx);
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.palette(window, cx)))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let k = &event.keystroke;
                if !(k.modifiers.platform || k.modifiers.control) {
                    return;
                }
                // ⌘1 … ⌘9, ⌘0: the tabs; ⌘R: check the server.
                match k.key.as_str() {
                    "r" => this.command(Command::Check, window, cx),
                    key => {
                        if let Some(n) = key.chars().next().and_then(|c| c.to_digit(10)) {
                            let i = (n as usize + 9) % 10;
                            if i < TABS.len() {
                                this.command(Command::Tab(i), window, cx);
                            }
                        }
                    }
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if !this.resizing {
                    return;
                }
                if event.pressed_button == Some(gpui::MouseButton::Left) {
                    let x = f32::from(event.position.x);
                    this.prefs.sidebar_width = x.clamp(180., 480.) as u32;
                } else {
                    // Let go outside the window.
                    this.resizing = false;
                    this.prefs.save(&state::config_dir());
                }
                cx.notify();
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.resizing {
                        this.resizing = false;
                        this.prefs.save(&state::config_dir());
                        cx.notify();
                    }
                }),
            )
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header)
            .children(strip)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .children(nav)
                    .child(sidebar)
                    .child(edge)
                    .child(
                        div()
                            .id("main")
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .overflow_x_hidden()
                            .overflow_y_scrollbar()
                            .child(main),
                    ),
            )
            .child(status)
            .with_animation(
                "main-in",
                gpui::Animation::new(Duration::from_millis(450))
                    .with_easing(gpui::ease_out_quint()),
                |view, delta| view.opacity(delta),
            )
            .into_any_element()
    }
}

use gpui::prelude::FluentBuilder as _;

fn s_of(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}
