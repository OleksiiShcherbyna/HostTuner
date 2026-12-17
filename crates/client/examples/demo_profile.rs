//! A signed-in profile for the window in a throwaway container (`cargo xtask screens`).
//! The password is random and thrown away: nobody signs in with it.
fn main() -> Result<(), String> {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).ok_or("give a folder")?);
    let password = tw_client::random_hex(16);
    tw_client::account::register(&dir, "demo", &password, &password)?;
    tw_client::account::remember(&dir)
}
