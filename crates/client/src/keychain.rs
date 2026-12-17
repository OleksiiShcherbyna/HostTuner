//! Server passwords kept between starts, only in the system's own password store: the login
//! keychain on a Mac, the Credential Manager on Windows, the Secret Service (`secret-tool`) on
//! Linux. Never in a file of ours.
//! Where there is no such store, passwords are asked for again, as before.
use std::{
    io::Write,
    process::{Command, Stdio},
};

const SERVICE: &str = "com.hosttuner.servers";
/// What it was called before; passwords kept then are still found, and moved on first use.
const OLD_SERVICE: &str = "com.tunewright.servers";

/// Values are kept as hex, so no character can change the meaning of a command.
fn encode(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

fn decode(hex: &str) -> Option<String> {
    let hex = hex.trim();
    if hex.is_empty() || !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// An account name that is safe on a command line.
fn account(key: &str) -> String {
    encode(key)
}

fn feed(program: &str, args: &[&str], input: &str) -> bool {
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut s| s.write_all(input.as_bytes()).is_ok());
    child.wait().is_ok_and(|s| s.success()) && written
}

fn ask(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| decode(&String::from_utf8_lossy(&out.stdout)))?
}

/// The Windows Credential Manager, through PowerShell and `advapi32`. The values are given in
/// the environment of that one process (hex, so nothing needs quoting), never on its command line.
const WINDOWS_SCRIPT: &str = r#"
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public class HtCred {
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
  public struct CRED { public uint Flags; public uint Type; public string TargetName; public string Comment;
    public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten; public uint BlobSize; public IntPtr Blob;
    public uint Persist; public uint AttrCount; public IntPtr Attrs; public string TargetAlias; public string UserName; }
  [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool CredWrite(ref CRED c, uint f);
  [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool CredRead(string t, uint type, uint f, out IntPtr p);
  [DllImport("advapi32.dll", CharSet=CharSet.Unicode)] static extern bool CredDelete(string t, uint type, uint f);
  [DllImport("advapi32.dll")] static extern void CredFree(IntPtr p);
  public static bool Set(string target, string value) {
    byte[] b = Encoding.Unicode.GetBytes(value);
    IntPtr blob = Marshal.AllocHGlobal(b.Length); Marshal.Copy(b, 0, blob, b.Length);
    CRED c = new CRED(); c.Type = 1; c.TargetName = target; c.UserName = "HostTuner"; c.Persist = 2;
    c.BlobSize = (uint)b.Length; c.Blob = blob;
    bool ok = CredWrite(ref c, 0); Marshal.FreeHGlobal(blob); return ok;
  }
  public static string Get(string target) {
    IntPtr p; if (!CredRead(target, 1, 0, out p)) return null;
    CRED c = (CRED)Marshal.PtrToStructure(p, typeof(CRED));
    byte[] b = new byte[c.BlobSize]; Marshal.Copy(c.Blob, b, 0, b.Length); CredFree(p);
    return Encoding.Unicode.GetString(b);
  }
  public static bool Del(string target) { return CredDelete(target, 1, 0); }
}
'@
$t = $env:HT_TARGET
switch ($env:HT_OP) {
  'set' { if ([HtCred]::Set($t, $env:HT_VALUE)) { exit 0 } else { exit 1 } }
  'get' { $v = [HtCred]::Get($t); if ($v -eq $null) { exit 1 } else { [Console]::Out.Write($v); exit 0 } }
  'del' { [void][HtCred]::Del($t); exit 0 }
}
exit 2
"#;

/// Runs the script with one operation; the output is what it printed.
fn windows(op: &str, service: &str, account: &str, value: &str) -> Option<String> {
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            WINDOWS_SCRIPT,
        ])
        .env("HT_OP", op)
        .env("HT_TARGET", format!("{service}/{account}"))
        .env("HT_VALUE", value)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    crate::quiet(&mut command);
    let out = command.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether it was kept.
pub fn store(key: &str, secret: &str) -> bool {
    let (account, value) = (account(key), encode(secret));
    if cfg!(windows) {
        windows("set", SERVICE, &account, &value).is_some()
    } else if cfg!(target_os = "macos") {
        // Given on standard input, so it is not seen in the list of processes.
        let line = format!("add-generic-password -U -s {SERVICE} -a {account} -w {value}\n");
        feed("security", &["-i"], &line)
    } else {
        let args = [
            "store",
            "--label=HostTuner",
            "service",
            SERVICE,
            "account",
            &account,
        ];
        feed("secret-tool", &args, &value)
    }
}

fn lookup(service: &str, account: &str) -> Option<String> {
    if cfg!(windows) {
        windows("get", service, account, "").and_then(|t| decode(&t))
    } else if cfg!(target_os = "macos") {
        ask(
            "security",
            &["find-generic-password", "-s", service, "-a", account, "-w"],
        )
    } else {
        ask(
            "secret-tool",
            &["lookup", "service", service, "account", account],
        )
    }
}

fn remove(service: &str, account: &str) {
    let _ = if cfg!(windows) {
        windows("del", service, account, "")
    } else if cfg!(target_os = "macos") {
        ask(
            "security",
            &["delete-generic-password", "-s", service, "-a", account],
        )
    } else {
        ask(
            "secret-tool",
            &["clear", "service", service, "account", account],
        )
    };
}

/// The password kept for `key`. One kept under the former name is moved to the new one.
pub fn load(key: &str) -> Option<String> {
    let account = account(key);
    if let Some(found) = lookup(SERVICE, &account) {
        return Some(found);
    }
    let old = lookup(OLD_SERVICE, &account)?;
    if store(key, &old) {
        remove(OLD_SERVICE, &account);
    }
    Some(old)
}

pub fn delete(key: &str) {
    let account = account(key);
    remove(SERVICE, &account);
    remove(OLD_SERVICE, &account);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_password_survives_the_encoding() {
        for text in ["p w", "-x\"'\\", "пароль"] {
            assert_eq!(decode(&encode(text)).as_deref(), Some(text));
        }
        assert_eq!(decode(""), None);
        assert_eq!(decode("zz"), None);
    }
}
