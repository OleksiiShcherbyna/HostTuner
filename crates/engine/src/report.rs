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
    let mut output = render_plan_with_sources(&profile.id, scan, items, profile.sources.clone());
    output.push_str(&categories(profile, scan, items));
    for check in &profile.checks {
        let (support, observed) = match check.interface.as_str() {
            "cpu-governor" if scan.cpu_governors.is_empty() => (
                "не поддерживается/не виден",
                "cpufreq-интерфейс отсутствует".to_owned(),
            ),
            "cpu-governor" => {
                let supported = scan
                    .cpu_governor_options
                    .values()
                    .filter(|values| values.iter().any(|v| v == &check.target))
                    .count();
                (
                    if supported == scan.cpu_governors.len() {
                        "поддерживается"
                    } else {
                        "частично или не поддерживается"
                    },
                    format!(
                        "governors {}/{} CPU поддерживают {}; текущие: {}",
                        supported,
                        scan.cpu_governors.len(),
                        check.target,
                        scan.cpu_governors
                            .iter()
                            .map(|(cpu, v)| format!("{cpu}={v}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            }
            "irq" => (
                if scan.irq_counts.is_empty() {
                    "счётчики недоступны"
                } else {
                    "только наблюдение"
                },
                format!(
                    "IRQ записей: {}; irqbalance доступен: {}",
                    scan.irq_counts.len(),
                    if scan.irqbalance_available {
                        "да"
                    } else {
                        "нет"
                    }
                ),
            ),
            "hugepages" => (
                if scan.sysctls.contains_key("vm.nr_hugepages") {
                    "поддерживается, без автоизменения"
                } else {
                    "интерфейс недоступен"
                },
                format!(
                    "текущий vm.nr_hugepages={}",
                    scan.sysctls
                        .get("vm.nr_hugepages")
                        .map(String::as_str)
                        .unwrap_or("неизвестно")
                ),
            ),
            "io-scheduler" => (
                if scan.io_scheduler_options.is_empty() {
                    "устройства не обнаружены"
                } else {
                    "проверено на обнаруженных устройствах"
                },
                scan.io_scheduler_options
                    .iter()
                    .map(|(d, opts)| {
                        format!(
                            "{d}: сейчас {}, доступны {}",
                            scan.io_schedulers.get(d).map(String::as_str).unwrap_or("?"),
                            opts.join("/")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
            "network" => (
                if scan.sysctls.contains_key("net.core.somaxconn") {
                    "поддерживается при измеренном переполнении"
                } else {
                    "интерфейс недоступен"
                },
                format!(
                    "net.core.somaxconn={}",
                    scan.sysctls
                        .get("net.core.somaxconn")
                        .map(String::as_str)
                        .unwrap_or("неизвестно")
                ),
            ),
            "swappiness" => (
                if scan.sysctls.contains_key("vm.swappiness") {
                    "поддерживается"
                } else {
                    "интерфейс недоступен"
                },
                format!(
                    "текущее vm.swappiness={}",
                    scan.sysctls
                        .get("vm.swappiness")
                        .map(String::as_str)
                        .unwrap_or("неизвестно")
                ),
            ),
            _ => ("неизвестно", String::new()),
        };
        output.push_str(&format!("\nПроверка: {} · {}\n  Поддержка: {support}. {observed}\n  Что делать: {}\n  Риск: {}\n  Замер в VM: {}\n", check.area, check.id, check.summary, check.risk, check.vm_note));
    }
    if !profile.checks.is_empty() {
        output.push_str("\nСравнение: выполните `sudo tw bench` до применения и `sudo tw bench --after` после. Значения governor, IRQ и scheduler показывают изменение настройки, но не доказывают снижение задержек на физическом сервере.\n");
    }
    output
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

fn categories(profile: &crate::Profile, scan: &HostScan, items: &[Recommendation]) -> String {
    let mut groups: [Vec<String>; 4] = Default::default();
    let mut classify =
        |key: &str, current: Option<&str>, target: &str, supported: bool, details: [&str; 3]| {
            let (group, reason) = if !scan.supported_platform || current.is_none() || !supported {
                (2, "Интерфейс или нужное значение недоступны")
            } else if current == Some(target) && !scan.conflicts.tuned {
                (1, "Значение уже установлено")
            } else if let Some(reason) = scan.conflicts.reason(key) {
                (3, reason)
            } else if items.iter().any(|r| r.key == key) {
                (0, "Условия выполнены")
            } else {
                (
                    3,
                    "Нет оснований для изменения. Проверьте нагрузку и лимит очереди приложения",
                )
            };
            let mut line = format!("  • {key} ({target}) — {reason}");
            let [source, support, avoid] = details;
            if !source.is_empty() {
                line.push_str(&format!(
                    "\n    Условия: {support}\n    Не применять: {avoid}\n    Источник: {source}"
                ));
            }
            groups[group].push(line);
        };
    for rule in &profile.rules {
        let current = scan.sysctls.get(&rule.key).map(String::as_str);
        classify(
            &rule.key,
            current,
            &rule.value,
            current.is_some_and(|v| v.parse::<u32>().is_ok()),
            [&rule.source, &rule.support, &rule.avoid_when],
        );
    }
    for check in &profile.checks {
        let details = [
            check.source.as_str(),
            check.support.as_str(),
            check.avoid_when.as_str(),
        ];
        match check.interface.as_str() {
            "cpu-governor" => {
                if scan.cpu_governors.is_empty() {
                    classify("cpu-governor", None, &check.target, false, details);
                }
                for (cpu, current) in &scan.cpu_governors {
                    let supported = scan
                        .cpu_governor_options
                        .get(cpu)
                        .is_some_and(|opts| opts.contains(&check.target));
                    classify(
                        &format!("cpu:{cpu}"),
                        Some(current),
                        &check.target,
                        supported,
                        details,
                    );
                }
            }
            "io-scheduler" => {
                if scan.io_scheduler_options.is_empty() {
                    classify("io-scheduler", None, "auto", false, details);
                }
                for (dev, opts) in &scan.io_scheduler_options {
                    let target = match scan.disk_rotational.get(dev) {
                        Some(true) => "mq-deadline",
                        Some(false) => "none",
                        None => "не определено",
                    };
                    classify(
                        &format!("block:{dev}"),
                        scan.io_schedulers.get(dev).map(String::as_str),
                        target,
                        opts.iter().any(|v| v == target),
                        details,
                    );
                }
            }
            _ => {}
        }
    }
    let mut out = String::new();
    for (heading, lines) in [
        "Применить",
        "Уже настроено",
        "Не поддерживается",
        "Опасно — пропущено",
    ]
    .into_iter()
    .zip(groups)
    {
        out.push_str(&format!("\n{heading} ({})\n", lines.len()));
        for line in lines {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}
