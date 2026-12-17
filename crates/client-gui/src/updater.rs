//! The client's own update, run in the background: look for a newer release and, where it can
//! be put in place by itself, download it.
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tw_client::update;

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    /// A newer version exists, to be taken from the releases page or built from the sources.
    Available(String),
    Loading(String),
    Ready {
        version: String,
        image: PathBuf,
    },
    Installing(String),
    Failed(String),
}

impl State {
    /// The newer version there is, if one is known.
    pub fn newer(&self) -> Option<&str> {
        match self {
            State::Available(v) | State::Ready { version: v, .. } => Some(v),
            _ => None,
        }
    }
}

pub struct Updater {
    state: Arc<Mutex<State>>,
    /// Whether to look without being asked.
    pub auto: Arc<AtomicBool>,
}

fn set(state: &Arc<Mutex<State>>, value: State) {
    *state.lock().unwrap_or_else(|e| e.into_inner()) = value;
}

fn get(state: &Arc<Mutex<State>>) -> State {
    state.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// One look. A failure is said only when the person asked.
fn look(state: &Arc<Mutex<State>>, asked: bool) {
    if matches!(
        get(state),
        State::Checking | State::Loading(_) | State::Ready { .. } | State::Installing(_)
    ) {
        return;
    }
    let before = get(state);
    if asked {
        set(state, State::Checking);
    }
    match update::latest_version() {
        Ok(Some(version)) if update::is_newer(env!("CARGO_PKG_VERSION"), &version) => {
            // Only a Mac application folder, or an unpacked release on Linux or Windows, can
            // replace itself.
            let release = update::running_app()
                .and_then(|_| update::latest().ok().flatten())
                .filter(|r| r.version == version);
            let Some(release) = release else {
                return set(state, State::Available(version));
            };
            set(state, State::Loading(version.clone()));
            match update::download(&release, &std::env::temp_dir().join("htc-update")) {
                Ok(image) => set(state, State::Ready { version, image }),
                Err(_) => set(state, State::Available(version)),
            }
        }
        Ok(_) => set(state, State::UpToDate),
        Err(e) if asked => set(state, State::Failed(e)),
        Err(_) => set(state, before),
    }
}

impl Updater {
    /// Looks at the start and every six hours. `TWC_NO_UPDATE=1` turns that off.
    pub fn start(auto: bool) -> Self {
        let off = std::env::var_os("TWC_NO_UPDATE").is_some();
        update::clean_leftovers();
        let updater = Updater {
            state: Arc::default(),
            auto: Arc::new(AtomicBool::new(auto && !off)),
        };
        let (state, auto) = (updater.state.clone(), updater.auto.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(4));
            loop {
                if auto.load(Ordering::Relaxed) {
                    look(&state, false);
                }
                std::thread::sleep(Duration::from_secs(6 * 3600));
            }
        });
        updater
    }

    pub fn state(&self) -> State {
        get(&self.state)
    }

    pub fn check(&self) {
        let state = self.state.clone();
        std::thread::spawn(move || look(&state, true));
    }

    /// Puts the downloaded version in place and starts it. The window closes when that is done.
    pub fn install(&self) {
        let State::Ready { version, image } = self.state() else {
            return;
        };
        let Some(app) = update::running_app() else {
            return;
        };
        let state = self.state.clone();
        set(&state, State::Installing(version));
        std::thread::spawn(move || match update::install(&image, &app) {
            Ok(()) => {
                update::relaunch(&app);
                std::process::exit(0);
            }
            Err(e) => set(&state, State::Failed(e)),
        });
    }
}
