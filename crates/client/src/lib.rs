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

/// The dark squares of a QR code for `text`, row by row; `None` if it is too long for one.
pub fn qr_modules(text: &str) -> Option<Vec<Vec<bool>>> {
    use qrcode::{Color, QrCode};
    let code = QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    Some(
        code.into_colors()
            .chunks(width)
            .map(|row| row.iter().map(|c| *c == Color::Dark).collect())
            .collect(),
    )
}

#[cfg(test)]
mod qr_tests {
    #[test]
    fn a_configuration_fits_in_a_code_and_the_code_is_square() {
        let text = "[Interface]\nPrivateKey = x\nAddress = 10.66.66.2/32\n\n[Peer]\nPublicKey = y\nEndpoint = 1.2.3.4:51820\nAllowedIPs = 10.66.66.0/24\n";
        let m = super::qr_modules(text).unwrap();
        assert!(m.len() >= 21 && m.iter().all(|r| r.len() == m.len()));
        // The three finder squares: the corner module is dark.
        assert!(m[0][0] && m[0][m.len() - 1] && m[m.len() - 1][0]);
        assert!(super::qr_modules(&"x".repeat(5000)).is_none());
    }
}

/// A number from 0 to 100 for how a server stands, from what the overview counted: each problem
/// takes 12, each warning 4, waiting security updates 3 each (up to 15), a needed reboot 5.
pub fn score(problems: u64, warnings: u64, security_updates: u64, reboot: bool) -> u8 {
    let lost =
        problems * 12 + warnings * 4 + (security_updates * 3).min(15) + if reboot { 5 } else { 0 };
    100u64.saturating_sub(lost) as u8
}

#[cfg(test)]
mod score_tests {
    #[test]
    fn a_clean_server_scores_100_and_trouble_takes_points_off() {
        assert_eq!(super::score(0, 0, 0, false), 100);
        assert_eq!(super::score(1, 2, 0, false), 80);
        assert_eq!(super::score(0, 0, 10, true), 80);
        assert_eq!(super::score(20, 0, 0, false), 0);
    }
}
