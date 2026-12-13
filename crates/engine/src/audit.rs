use crate::HostScan;
pub fn findings(scan: &HostScan) -> Vec<String> {
    let mut out = Vec::new();
    if scan
        .cpu_mitigations
        .as_deref()
        .is_some_and(|s| s.contains("mitigations=off"))
    {
        out.push("Parameter mitigations=off: check whether CPU protection is disabled.".into());
    }
    if scan.os.is_none() || scan.kernel.is_none() {
        out.push("Some system details could not be determined.".into());
    }
    if !scan.supported_platform {
        out.push(
            "The OS or architecture is outside the tested support list; settings cannot be applied."
                .into(),
        );
    }
    match scan.firewall.as_deref() {
        None => out.push("Could not determine the firewall state; check it manually.".into()),
        Some(status)
            if status.to_ascii_lowercase().contains("inactive")
                || status.contains("no rules found") =>
        {
            out.push(
                "The firewall is off or no active rules were found; Tunewright will not change it."
                    .into(),
            );
        }
        _ => {}
    }
    out
}
