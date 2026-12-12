use crate::HostScan;
pub fn findings(scan: &HostScan) -> Vec<String> {
    let mut out = Vec::new();
    if scan
        .cpu_mitigations
        .as_deref()
        .is_some_and(|s| s.contains("mitigations=off"))
    {
        out.push("Параметр mitigations=off: проверьте, не отключена ли защита CPU.".into());
    }
    if scan.os.is_none() || scan.kernel.is_none() {
        out.push("Не удалось определить часть сведений о системе.".into());
    }
    if !scan.supported_platform {
        out.push(
            "ОС или архитектура вне проверенного списка поддержки; применять настройки нельзя."
                .into(),
        );
    }
    match scan.firewall.as_deref() {
        None => out.push("Не удалось определить состояние firewall; проверьте его вручную.".into()),
        Some(status)
            if status.to_ascii_lowercase().contains("inactive")
                || status.contains("правила не найдены") =>
        {
            out.push("Firewall выключен или активные правила не обнаружены; Tunewright не будет его менять.".into());
        }
        _ => {}
    }
    out
}
