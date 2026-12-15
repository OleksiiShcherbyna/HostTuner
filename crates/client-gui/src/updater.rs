//! The client's own update, run in the background: look for a newer release, download it,
//! and when the person agrees put it in place and start it again.
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tw_client::update;

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Loading(String),
    Ready {
        version: String,
        image: PathBuf,
    },
    Installing(String),
    Failed(String),
}

pub fn label(state: &State) -> String {
    format!("{state:?}")
}

fn set(state: &Arc<Mutex<State>>, value: State) {
    *state.lock().unwrap_or_else(|e| e.into_inner()) = value;
}

/// Checks now and then. Only a copy that runs from an application folder updates itself, and
/// `TWC_NO_UPDATE=1` turns it off.
pub fn start() -> Arc<Mutex<State>> {
    let state = Arc::new(Mutex::new(State::Idle));
    if std::env::var_os("TWC_NO_UPDATE").is_some() || update::running_app().is_none() {
        return state;
    }
    let shared = state.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        loop {
            let ready = matches!(
                *shared.lock().unwrap_or_else(|e| e.into_inner()),
                State::Ready { .. } | State::Installing(_)
            );
            if !ready {
                match update::latest() {
                    Ok(Some(release))
                        if update::is_newer(env!("CARGO_PKG_VERSION"), &release.version) =>
                    {
                        set(&shared, State::Loading(release.version.clone()));
                        let dir = std::env::temp_dir().join("twc-update");
                        match update::download(&release, &dir) {
                            Ok(image) => set(
                                &shared,
                                State::Ready {
                                    version: release.version,
                                    image,
                                },
                            ),
                            Err(e) => set(&shared, State::Failed(e)),
                        }
                    }
                    // Up to date, or no release with the files we need, or no network.
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
    state
}

/// Puts the downloaded version in place and starts it. The window closes when that is done.
pub fn install(state: Arc<Mutex<State>>) {
    let (version, image) = match state.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        State::Ready { version, image } => (version, image),
        _ => return,
    };
    let Some(app) = update::running_app() else {
        return;
    };
    set(&state, State::Installing(version));
    std::thread::spawn(move || match update::install(&image, &app) {
        Ok(()) => {
            update::relaunch(&app);
            std::process::exit(0);
        }
        Err(e) => set(&state, State::Failed(e)),
    });
}
