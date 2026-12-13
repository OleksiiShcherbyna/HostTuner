use clap::{Parser, Subcommand};
use tw_engine::{audit, build_plan, profiles, report, scan_host};

#[derive(Parser)]
#[command(
    name = "tw",
    version,
    about = "Tunewright — безопасная настройка Linux-сервера"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    Scan,
    Plan {
        #[arg(default_value = "common")]
        profile: String,
    },
    Audit,
    Bench {
        #[arg(long)]
        after: bool,
        /// Explicit remote iperf3 server; the benchmark sends network traffic for five seconds.
        #[arg(long)]
        iperf_peer: Option<String>,
        /// Opt in to writing and reading a 16 MiB temporary scratch file for fio.
        #[arg(long)]
        fio_scratch: bool,
    },
    Report,
    Apply {
        profile: String,
    },
    Rollback {
        #[arg(default_value = "latest")]
        transaction: String,
    },
    Confirm {
        transaction: String,
    },
    #[command(hide = true)]
    RollbackGuard {
        transaction: String,
    },
}
fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let Some(command) = cli.command else {
        return tw_engine::tui::run();
    };
    match command {
        Command::Scan => {
            let s = scan_host();
            println!("{}", report::render_plan("сканирование", &s, &[]));
            println!(
                "CPU: {} ({})\nОЗУ: {} КиБ\nДиски: {}\nИнтерфейсы: {}\nМаршруты: {}\nСлушающие порты: {}\n",
                s.cpu_model.as_deref().unwrap_or("не определён"),
                s.cpu_count
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "?".into()),
                s.memory_total_kib
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "?".into()),
                s.disks.join(", "),
                s.interfaces.join(", "),
                s.routes.join(", "),
                s.listening_ports.join(", ")
            );
            if !s.listener_queues.is_empty() {
                println!(
                    "TCP backlog: {}",
                    s.listener_queues
                        .iter()
                        .map(|queue| queue.attribution())
                        .collect::<Vec<_>>()
                        .join("; ")
                );
            }
            println!(
                "Виртуализация: {}\nСлужбы systemd: {}\nFirewall: {}\nЗащита CPU: {}\nПереполнения TCP: {} за 500 мс (суммарно с загрузки: {})\n",
                s.virtualization.as_deref().unwrap_or("не определена"),
                s.services
                    .as_ref()
                    .map(|services| format!("{} активны: {}", services.len(), services.join(", ")))
                    .unwrap_or_else(|| "не удалось получить через systemd".into()),
                s.firewall.as_deref().unwrap_or("статус неизвестен"),
                s.cpu_mitigations.as_deref().unwrap_or("данные недоступны"),
                s.listen_overflow_delta
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "не удалось измерить".into()),
                s.listen_overflows
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "данные недоступны".into()),
            );
        }
        Command::Plan { profile } => {
            let s = scan_host();
            let p = profiles::load(
                &profile,
                &[std::path::PathBuf::from("/etc/tunewright/profiles")],
            )?;
            let plan = build_plan(&p, &s);
            print!("{}", report::render_profile(&p, &s, &plan));
        }
        Command::Audit => {
            let s = scan_host();
            let f = audit::findings(&s);
            if f.is_empty() {
                println!("Явных проблем по доступным проверкам не обнаружено.");
            } else {
                for x in f {
                    println!("• {x}");
                }
            }
        }
        Command::Bench {
            after,
            iperf_peer,
            fio_scratch,
        } => {
            require_root()?;
            let scan = scan_host();
            let mut measurement = tw_engine::bench::measure(&scan);
            measurement.tools =
                tw_engine::bench::run_optional_tools(iperf_peer.as_deref(), fio_scratch);
            let dir = std::path::Path::new("/var/lib/tunewright/benchmarks");
            if after {
                let before = tw_engine::bench::load_baseline(std::path::Path::new("/"))?;
                anyhow::ensure!(
                    tw_engine::bench::matches_host(&before, &scan),
                    "Хост изменился после базового замера; выполните `sudo tw bench` заново"
                );
                std::fs::create_dir_all(dir)?;
                std::fs::write(
                    dir.join("after.json"),
                    serde_json::to_vec_pretty(&measurement)?,
                )?;
                print!(
                    "{}",
                    tw_engine::bench::render_comparison(&before, &measurement)
                );
            } else {
                tw_engine::bench::store_baseline(std::path::Path::new("/"), &measurement)?;
                println!(
                    "Базовый замер сохранён: {} операций/с. Он короткий и синтетический; прирост приложений не гарантируется.",
                    measurement.operations_per_second
                );
                for tool in &measurement.tools {
                    println!("{}: {}", tool.tool, tool.result);
                }
            }
        }
        Command::Report => {
            let s = scan_host();
            print!("{}", report::render_plan("отчёт", &s, &[]));
            let dir = std::path::Path::new("/var/lib/tunewright/benchmarks");
            if let (Ok(before), Ok(after)) = (
                tw_engine::bench::load_baseline(std::path::Path::new("/")),
                std::fs::read(dir.join("after.json")).and_then(|bytes| {
                    serde_json::from_slice(&bytes).map_err(std::io::Error::other)
                }),
            ) {
                print!("{}", tw_engine::bench::render_comparison(&before, &after));
            } else {
                println!("Нет пары базового и повторного замеров.");
            }
        }
        Command::Apply { profile } => {
            require_root()?;
            let scan = scan_host();
            let baseline = tw_engine::bench::load_baseline(std::path::Path::new("/"))?;
            anyhow::ensure!(
                tw_engine::bench::matches_host(&baseline, &scan),
                "Базовый замер относится к другой конфигурации; сначала выполните `sudo tw bench`"
            );
            let profile = profiles::load(
                &profile,
                &[std::path::PathBuf::from("/etc/tunewright/profiles")],
            )?;
            let plan = build_plan(&profile, &scan);
            print!("{}", report::render_profile(&profile, &scan, &plan));
            anyhow::ensure!(!plan.is_empty(), "План пуст; применять нечего");
            println!("Для подтверждения введите ПРИМЕНИТЬ:");
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            anyhow::ensure!(
                answer.trim() == "ПРИМЕНИТЬ",
                "Подтверждение не совпало; изменений нет"
            );
            let reboot = plan.iter().any(|item| item.reboot_required);
            if reboot {
                println!(
                    "Для части настроек потребуется ручная перезагрузка. Автоматической перезагрузки не будет. Для согласия введите С ПЕРЕЗАГРУЗКОЙ"
                );
                answer.clear();
                std::io::stdin().read_line(&mut answer)?;
                anyhow::ensure!(
                    answer.trim() == "С ПЕРЕЗАГРУЗКОЙ",
                    "Нет отдельного согласия. Изменений нет"
                );
            }
            let id = tw_engine::apply::apply_confirmed(
                std::path::Path::new("/"),
                &plan,
                true,
                reboot,
                &tw_engine::network_guard::SystemdGuard,
            )?;
            if plan.iter().any(|item| item.key.starts_with("net.")) {
                println!(
                    "Настройки временно применены; эффект ещё не подтверждён замером. Проверьте доступ по SSH в течение 2 минут: sudo tw confirm {id}. Если последующий замер завершится ошибкой, откатите настройки: sudo tw rollback {id}. Без подтверждения SSH Tunewright автоматически отменит сетевое изменение."
                );
            } else {
                println!(
                    "Настройки применены, но их эффект ещё не подтверждён замером. Для возврата исходных значений выполните: sudo tw rollback {id}."
                );
            }
        }
        Command::Rollback { transaction } => {
            require_root()?;
            let id = tw_engine::apply::rollback(std::path::Path::new("/"), &transaction)?;
            println!("Транзакция {id} отменена; прежние значения восстановлены.");
        }
        Command::Confirm { transaction } => {
            require_root()?;
            let id = tw_engine::apply::confirm(
                std::path::Path::new("/"),
                &transaction,
                &tw_engine::network_guard::SystemdGuard,
            )?;
            println!("Доступ подтверждён; автоматический откат для {id} отменён.");
        }
        Command::RollbackGuard { transaction } => {
            require_root()?;
            if tw_engine::apply::rollback_guard(
                std::path::Path::new("/"),
                &transaction,
                &tw_engine::network_guard::SystemdGuard,
            )? {
                println!("Неподтверждённая транзакция {transaction} автоматически отменена.");
            }
        }
    }
    Ok(())
}

fn require_root() -> anyhow::Result<()> {
    #[cfg(unix)]
    anyhow::ensure!(
        unsafe { libc::geteuid() } == 0,
        "Команда требует root; запустите через sudo"
    );
    Ok(())
}
