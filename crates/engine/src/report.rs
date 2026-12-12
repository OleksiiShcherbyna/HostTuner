use crate::{HostScan, Recommendation};
pub fn render_plan(profile: &str, scan: &HostScan, items: &[Recommendation]) -> String {
    render_plan_with_sources(
        profile,
        scan,
        items,
        crate::profiles::builtin(profile)
            .ok()
            .map(|p| p.sources)
            .unwrap_or_default(),
    )
}

pub fn render_profile(
    profile: &crate::Profile,
    scan: &HostScan,
    items: &[Recommendation],
) -> String {
    render_plan_with_sources(&profile.id, scan, items, profile.sources.clone())
}

fn render_plan_with_sources(
    profile: &str,
    scan: &HostScan,
    items: &[Recommendation],
    sources: Vec<String>,
) -> String {
    let mut out = format!(
        "Профиль: {profile}\nОС: {}\nЯдро: {}\nАрхитектура: {}\nПоддерживаемая платформа: {}\n",
        scan.os.as_deref().unwrap_or("не определена"),
        scan.kernel.as_deref().unwrap_or("не определено"),
        scan.architecture,
        if scan.supported_platform {
            "да"
        } else {
            "нет"
        }
    );
    if !sources.is_empty() {
        out.push_str("Источники профиля:\n");
        for source in sources {
            out.push_str(&format!("  - {source}\n"));
        }
    }
    if !scan.supported_platform {
        out.push_str(
            "Автоматические рекомендации отключены: ОС или архитектура вне списка поддержки.\n",
        );
    }
    if let Some(delta) = scan.listen_overflow_delta {
        out.push_str(&format!(
            "Дельта переполнений TCP за короткий интервал: {}.\n",
            delta
        ));
    }
    if items.is_empty() {
        out.push_str("Изменения не рекомендуются: нет подходящих подтверждённых условий.\n");
        if profile == "web" {
            if scan.listen_overflow_delta.unwrap_or(0) > 0 {
                let attributed = scan.listener_queues.iter().any(|listener| {
                    listener.at_capacity() && listener.process.is_some() && listener.pid.is_some()
                });
                if !attributed {
                    out.push_str("Счётчик переполнений общий для сетевого пространства имён; не найден заполненный TCP backlog с определёнными процессом и портом. Настройка не предлагается.\n");
                } else {
                    out.push_str("Очередь-кандидат найдена, но приложение должно запрашивать backlog выше текущего лимита. Проверьте конфигурацию приложения; автоматического изменения без этого доказательства нет.\n");
                }
            } else {
                out.push_str("В коротком интервале роста ListenOverflows не обнаружено; прошлые накопленные значения не считаются доказательством текущей проблемы.\n");
            }
        }
    }
    for item in items {
        out.push_str(&format!("\n{}\n  {}: {} → {}\n  Зачем: {}\n  Ожидаемый эффект: {}\n  Риск: {}\n  Перезапуск службы: {}\n  Перезагрузка: {}\n  Основание: {}\n", item.id, item.key, item.current, item.proposed, item.summary, item.expected_effect, item.risk, item.service_restart.as_deref().unwrap_or("не требуется"), if item.reboot_required {"да"} else {"нет"}, item.evidence));
    }
    out
}
