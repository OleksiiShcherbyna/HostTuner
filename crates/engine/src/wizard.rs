//! Общий путь для мастера и `tw run`: те же шаги, те же согласия, те же проверки.
use crate::{Profile, Recommendation, apply, bench, build_plan, network_guard, profiles, report};
use std::io::{BufRead, Write};

pub const STEPS: [&str; 9] = [
    "Проверка",
    "Для чего сервер",
    "Замер до",
    "План",
    "Согласие",
    "Применение",
    "Проверка доступа",
    "Замер после",
    "Оставить или откатить",
];

/// Варианты задачи: (название для человека, идентификатор профиля).
pub const PURPOSES: [(&str, &str); 6] = [
    ("Веб-сайт", "web"),
    ("База данных", "database"),
    ("Блокчейн-нода", "blockchain"),
    ("Малая задержка", "low-latency"),
    ("Файловый сервер", "files"),
    ("Не знаю (только диагностика)", "common"),
];

/// Термины и объяснение одной фразой.
pub const GLOSSARY: [(&str, &str); 14] = [
    (
        "sysctl",
        "настройка ядра Linux, которую можно менять без перезагрузки",
    ),
    (
        "swappiness",
        "насколько охотно система выгружает память на диск",
    ),
    ("governor", "режим, по которому процессор меняет частоту"),
    (
        "scheduler",
        "порядок, в котором ядро отправляет запросы на диск",
    ),
    (
        "IRQ",
        "прерывание: сигнал от устройства, который отвлекает процессор",
    ),
    (
        "huge pages",
        "крупные страницы памяти, которые снижают накладные расходы больших программ",
    ),
    (
        "somaxconn",
        "длина очереди входящих подключений к программе",
    ),
    ("backlog", "очередь подключений, которые ещё не приняты"),
    ("p95", "время, в которое укладываются 95% операций"),
    ("p99", "время, в которое укладываются 99% операций"),
    ("медиана", "среднее по порядку значение из пяти прогонов"),
    ("TuneD", "служба, которая сама меняет настройки сервера"),
    (
        "транзакция",
        "набор изменений, который откатывается целиком",
    ),
    (
        "откат",
        "возврат всех значений к тем, что были до применения",
    ),
];

pub fn progress(step: usize) -> String {
    let parts: Vec<String> = STEPS
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mark = match i.cmp(&step) {
                std::cmp::Ordering::Less => "✓",
                std::cmp::Ordering::Equal => "●",
                std::cmp::Ordering::Greater => "○",
            };
            format!("{mark} {name}")
        })
        .collect();
    format!(
        "Шаг {} из {}: {}\n{}",
        step + 1,
        STEPS.len(),
        STEPS[step],
        parts.join(" → ")
    )
}

/// Объяснения только тех терминов, которые встречаются в тексте.
pub fn glossary_for(text: &str) -> String {
    let lower = text.to_lowercase();
    let found: Vec<String> = GLOSSARY
        .iter()
        .filter(|(term, _)| lower.contains(&term.to_lowercase()))
        .map(|(term, meaning)| format!("  • {term} — {meaning}"))
        .collect();
    if found.is_empty() {
        String::new()
    } else {
        format!("\nЧто значат слова:\n{}\n", found.join("\n"))
    }
}

pub fn canonical_profile(name: &str) -> &str {
    match name {
        "file-server" | "files" => "files",
        other => other,
    }
}

pub fn load_profile(name: &str) -> anyhow::Result<Profile> {
    let id = canonical_profile(name);
    if id == "common" {
        return profiles::builtin(id);
    }
    profiles::load(id, &["/etc/tunewright/profiles".into()])
}

pub struct Settings {
    pub root: std::path::PathBuf,
    pub options: bench::Options,
    /// В тестах root не нужен; в бою всегда true.
    pub require_root: bool,
}

fn ask(input: &mut dyn BufRead) -> anyhow::Result<String> {
    let mut line = String::new();
    input.read_line(&mut line)?;
    Ok(line.trim().to_string())
}

fn is_root() -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn needs_ssh_check(plan: &[Recommendation]) -> bool {
    plan.iter().any(|item| item.key.starts_with("net."))
}

fn verdict_is_bad(text: &str) -> bool {
    text.contains("не подтвержд")
        || text.contains("НЕ ПОДТВЕРЖД")
        || text.contains("хуже")
        || text.contains("Хуже")
}

/// Полный путь `tw run`. Любой ответ, кроме точного слова согласия, означает отказ.
pub fn run(
    profile_name: &str,
    settings: &Settings,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !settings.require_root || is_root(),
        "Команда меняет систему и измеряет нагрузку: запустите через sudo"
    );
    // 1. Проверка (только чтение)
    writeln!(out, "{}\n", progress(0))?;
    let host = crate::scan_host();
    write!(
        out,
        "{}",
        report::render_plan("проверка сервера", &host, &[])
    )?;
    for finding in crate::audit::findings(&host) {
        writeln!(out, "• {finding}")?;
    }
    anyhow::ensure!(
        host.supported_platform,
        "Эта система вне проверенного списка (Ubuntu 24.04 и Debian 13, x86-64). Ничего не меняю"
    );
    // 2. Для чего сервер
    writeln!(out, "\n{}", progress(1))?;
    let profile = load_profile(profile_name)?;
    writeln!(out, "Выбрана задача: {}\n", profile.title)?;
    if canonical_profile(profile_name) == "common" {
        writeln!(
            out,
            "Режим «только диагностика»: изменений не будет. Проверка выше — весь результат."
        )?;
        return Ok(());
    }
    // 3. Замер до
    writeln!(out, "\n{}", progress(2))?;
    writeln!(
        out,
        "{}\nДля запуска введите ЗАМЕР. Другой ответ отменит запуск.",
        settings.options.warning()?
    )?;
    anyhow::ensure!(
        ask(input)? == "ЗАМЕР",
        "Замер отменён. Нагрузка не запускалась, изменений нет"
    );
    writeln!(
        out,
        "{}",
        bench::run_approved(&settings.root, &settings.options, false)?
    )?;
    // 4. План
    writeln!(out, "\n{}", progress(3))?;
    let host = crate::scan_host();
    let baseline = bench::load_baseline(&settings.root)?;
    anyhow::ensure!(
        bench::matches_host(&baseline, &host),
        "Базовый замер относится к другой конфигурации. Повторите запуск"
    );
    let plan = build_plan(&profile, &host);
    let preview = report::render_profile(&profile, &host, &plan);
    writeln!(out, "{preview}{}", glossary_for(&preview))?;
    if plan.is_empty() {
        writeln!(out, "Подходящих изменений нет. Ничего не менялось.")?;
        return Ok(());
    }
    // 5. Согласие
    writeln!(out, "\n{}", progress(4))?;
    writeln!(
        out,
        "Все изменения можно вернуть командой `sudo tw rollback ID`.\nДля применения введите ПРИМЕНИТЬ. Другой ответ — ничего не менять:"
    )?;
    anyhow::ensure!(
        ask(input)? == "ПРИМЕНИТЬ",
        "Подтверждение не совпало. Изменений нет"
    );
    let reboot = plan.iter().any(|item| item.reboot_required);
    if reboot {
        writeln!(
            out,
            "Часть настроек заработает только после ручной перезагрузки; сама программа сервер не перезагрузит. Для отдельного согласия введите С ПЕРЕЗАГРУЗКОЙ:"
        )?;
        anyhow::ensure!(
            ask(input)? == "С ПЕРЕЗАГРУЗКОЙ",
            "Нет отдельного согласия на перезагрузку. Изменений нет"
        );
    }
    // 6. Применение
    writeln!(out, "\n{}", progress(5))?;
    let id = apply::apply_confirmed(
        &settings.root,
        &plan,
        true,
        reboot,
        &network_guard::SystemdGuard,
    )?;
    writeln!(out, "Изменения внесены. Номер транзакции: {id}")?;
    // 7. Проверка доступа
    writeln!(out, "\n{}", progress(6))?;
    if needs_ssh_check(&plan) {
        writeln!(
            out,
            "Изменены сетевые настройки. Откройте НОВЫЙ сеанс SSH и убедитесь, что вход работает. Затем введите ДОСТУП ЕСТЬ. Без подтверждения за 2 минуты настройки откатятся сами:"
        )?;
        if ask(input)? == "ДОСТУП ЕСТЬ" {
            apply::confirm(&settings.root, &id, &network_guard::SystemdGuard)?;
            writeln!(out, "Доступ подтверждён, таймер автоотката отменён.")?;
        } else {
            writeln!(
                out,
                "Доступ не подтверждён. Таймер автоотката остаётся активным: настройки вернутся сами. Остановка. Чтобы вернуть вручную: sudo tw rollback {id}"
            )?;
            return Ok(());
        }
    } else {
        writeln!(
            out,
            "Сетевые настройки не менялись, отдельная проверка доступа не нужна."
        )?;
    }
    // 8. Замер после
    writeln!(out, "\n{}", progress(7))?;
    writeln!(
        out,
        "{}\nДля повторного замера введите ЗАМЕР. Без него эффект остаётся не подтверждённым:",
        settings.options.warning()?
    )?;
    let verdict = if ask(input)? == "ЗАМЕР" {
        let text = bench::run_approved(&settings.root, &settings.options, true)?;
        writeln!(out, "{text}")?;
        text
    } else {
        let text = "Повторный замер не выполнен: эффект НЕ ПОДТВЕРЖДЁН.".to_string();
        writeln!(out, "{text}")?;
        text
    };
    // 9. Оставить или откатить
    writeln!(out, "\n{}", progress(8))?;
    if verdict_is_bad(&verdict) {
        writeln!(out, "Улучшение не подтверждено. Рекомендуется откат.")?;
    }
    writeln!(out, "Введите ОСТАВИТЬ или ОТКАТИТЬ:")?;
    match ask(input)?.as_str() {
        "ОТКАТИТЬ" => {
            apply::rollback(&settings.root, &id)?;
            writeln!(
                out,
                "Транзакция {id} отменена. Прежние значения восстановлены."
            )?;
        }
        "ОСТАВИТЬ" => writeln!(
            out,
            "Изменения оставлены. Откат в любой момент: sudo tw rollback {id}"
        )?,
        _ => writeln!(
            out,
            "Выбор не сделан, изменения остаются. Откат в любой момент: sudo tw rollback {id}"
        )?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_marks_done_current_and_next() {
        let text = progress(2);
        assert!(text.starts_with("Шаг 3 из 9: Замер до"));
        assert!(text.contains("✓ Проверка"));
        assert!(text.contains("● Замер до"));
        assert!(text.contains("○ Оставить или откатить"));
    }

    #[test]
    fn glossary_explains_only_present_terms() {
        let text = glossary_for("vm.swappiness и governor, p99");
        assert!(text.contains("swappiness —") && text.contains("governor —"));
        assert!(text.contains("p99 —"));
        assert!(!text.contains("TuneD —"));
        assert!(glossary_for("ничего").is_empty());
    }

    #[test]
    fn every_glossary_phrase_is_one_sentence() {
        for (_, meaning) in GLOSSARY {
            assert!(!meaning.contains(". ") && !meaning.ends_with('.'));
        }
    }

    #[test]
    fn file_server_alias_maps_to_files() {
        assert_eq!(canonical_profile("file-server"), "files");
        assert_eq!(canonical_profile("web"), "web");
    }

    #[test]
    fn purposes_cover_all_requested_tasks() {
        assert_eq!(PURPOSES.len(), 6);
        assert!(PURPOSES.iter().any(|(_, id)| *id == "common"));
    }

    #[test]
    fn declined_measurement_stops_before_any_change() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            root: dir.path().into(),
            options: bench::Options::default(),
            require_root: false,
        };
        let mut out = Vec::new();
        let result = run("low-latency", &settings, &mut "нет\n".as_bytes(), &mut out);
        // На неподдерживаемом хосте остановка тоже безопасна; в обоих случаях ничего не записано.
        assert!(result.is_err());
        assert!(!dir.path().join("var/lib/tunewright").exists());
    }

    #[test]
    fn root_is_required_for_real_runs() {
        if is_root() {
            return;
        }
        let settings = Settings {
            root: "/nonexistent".into(),
            options: bench::Options::default(),
            require_root: true,
        };
        let mut out = Vec::new();
        assert!(run("web", &settings, &mut "".as_bytes(), &mut out).is_err());
        assert!(out.is_empty());
    }
}
