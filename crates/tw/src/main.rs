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
        /// Адрес разрешённого сервера iperf3.
        #[arg(long)]
        iperf_peer: Option<String>,
        /// Разрешить fio временные файлы по 16 МиБ.
        #[arg(long)]
        fio_scratch: bool,
        /// Только встроенный тест CPU.
        #[arg(long)]
        cpu_only: bool,
        /// Имя подготовленной локальной тестовой БД PostgreSQL.
        #[arg(long)]
        pgbench_db: Option<String>,
        /// Адрес тестовой страницы для GET-запросов.
        #[arg(long)]
        wrk_url: Option<String>,
    },
    /// Полный путь: проверка, замер, план, согласие, применение, замер после, итог.
    Run {
        #[arg(long)]
        profile: String,
        /// Адрес разрешённого сервера iperf3.
        #[arg(long)]
        iperf_peer: Option<String>,
        /// Только встроенный тест CPU.
        #[arg(long)]
        cpu_only: bool,
    },
    Report {
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },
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
#[derive(Clone, clap::ValueEnum)]
enum Format {
    Text,
    Json,
    Markdown,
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
            cpu_only,
            pgbench_db,
            wrk_url,
        } => {
            require_root()?;
            let options = tw_engine::bench::Options {
                iperf_peer,
                fio_scratch,
                cpu_only,
                pgbench_db,
                wrk_url,
            };
            eprintln!(
                "{}\nДля запуска введите ЗАМЕР. Другой ответ отменит тест.",
                options.warning()?
            );
            let mut input = String::new();
            std::io::stdin().read_line(&mut input)?;
            anyhow::ensure!(
                input.trim() == "ЗАМЕР",
                "Замер отменён. Нагрузка не запускалась"
            );
            print!(
                "{}",
                tw_engine::bench::run_approved(std::path::Path::new("/"), &options, after)?
            );
        }
        Command::Run {
            profile,
            iperf_peer,
            cpu_only,
        } => {
            let options = tw_engine::bench::Options {
                iperf_peer,
                cpu_only,
                ..Default::default()
            };
            let settings = tw_engine::wizard::Settings {
                root: "/".into(),
                options,
                require_root: true,
            };
            tw_engine::wizard::run(
                &profile,
                &settings,
                &mut std::io::stdin().lock(),
                &mut std::io::stdout(),
            )?;
        }
        Command::Report { format } => {
            let root = std::path::Path::new("/");
            if matches!(format, Format::Text) {
                print!("{}", report::render_plan("отчёт", &scan_host(), &[]));
            }
            match tw_engine::bench::load_pair(root) {
                Ok((before, after)) => match format {
                    Format::Text => {
                        print!("{}", tw_engine::bench::render_comparison(&before, &after))
                    }
                    Format::Json => println!(
                        "{}",
                        serde_json::to_string_pretty(&tw_engine::bench::export_json(
                            &before, &after
                        ))?
                    ),
                    Format::Markdown => {
                        print!("{}", tw_engine::bench::export_markdown(&before, &after))
                    }
                },
                Err(_) if matches!(format, Format::Text) => {
                    println!("Нет пары базового и повторного замеров.")
                }
                Err(e) => anyhow::bail!("Нет пары замеров для экспорта — {e}"),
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
