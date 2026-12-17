//! The part of the HostTuner client that does not draw anything: the server list, the job queue,
//! and everything that goes through the system `ssh`. The window is in `crates/client-gui`.
/// On Windows a program without a console would open one for every command it starts.
pub(crate) fn quiet(command: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub mod account;
pub mod actions;
pub mod compare;
pub mod digest;
pub mod i18n;
pub mod keychain;
pub mod keys;
pub mod loglevel;
pub mod model;
pub mod pdf;
pub mod report;
pub mod sites;
pub mod ssh;
pub mod sshconfig;
pub mod state;
pub mod terminal;
pub mod tunnels;
pub mod update;
pub mod watch;

/// Random bytes from the operating system as hexadecimal text.
pub fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    // Without randomness a temporary name would be guessable, so there is nothing to fall back to.
    getrandom::fill(&mut buffer).expect("the operating system gave no random numbers");
    buffer.iter().map(|b| format!("{b:02x}")).collect()
}
