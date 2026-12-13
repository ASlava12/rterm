use super::project::Project;
use serde_json::Value;

pub(super) fn poll(p: &mut Project) -> Option<Value> {
    use super::acp::Event;
    if let Some(current) = p
        .report
        .as_ref()
        .filter(|v| v["kind"] == "detached" && v["session"].as_str() == p.session.as_deref())
    {
        match p.watch.as_ref()?.events.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Ok(Event::Report(report))
                if report["run"] == current["run"] && report["session"] == current["session"] =>
            {
                if !matches!(report["status"].as_str(), Some("running" | "stopping")) {
                    p.watch = None;
                }
                return Some(report);
            }
            _ => p.notice = "Наблюдение прервано. Проверьте /background.".into(),
        }
    }
    p.watch = None;
    None
}
pub(super) fn label(report: &Value) -> &'static str {
    match report["status"].as_str() {
        Some("running") => "Фоновая задача в rookd · можно закрыть rterm",
        Some("finished") => "Фоновый ответ готов",
        Some("stopping") => "Останавливаю фоновую задачу…",
        Some("cancelled") => "Фоновая задача отменена",
        Some("interrupted") if report["canContinue"] == true => {
            "Фоновая задача прервана · можно продолжить по журналу"
        }
        Some("interrupted") if report["superseded"] == true => {
            "После сбоя в сессии уже началась другая задача"
        }
        Some("interrupted") => "Связь с задачей потеряна · проверьте историю и изменения",
        Some("none") => "В этой сессии нет фоновой задачи. Введите `/background задача`.",
        Some("stopped") => "Агент остановился до завершения задачи",
        _ => "Ошибка фоновой задачи · проверьте историю и изменения",
    }
}
pub(super) fn view(ui: &mut egui::Ui, r: &Value, p: &Project, quick: &mut Option<String>) {
    let Some(id) = p
        .session
        .as_deref()
        .filter(|id| Some(*id) == r["session"].as_str())
    else {
        return;
    };
    if r["status"] == "none" {
        return;
    }
    if p.prompt_log {
        ui.strong(label(r));
    }
    if let Some(role) = r["role"].as_str() {
        ui.strong(format!("Исполнитель · {role}"));
        if r["status"] == "interrupted" {
            ui.weak("Проверьте /teams и /diff перед повторным поручением.");
        }
    }
    let running = r["status"] == "running";
    ui.weak(format!(
        "Шаг {} · Вызовов {} · {}",
        r["step"],
        r["tools"],
        r["tool"].as_str().unwrap_or("—")
    ));
    if let Some(mode) = r["mode"].as_str() {
        ui.weak(format!("Режим · {mode}"));
    }
    if r["checkpointFailed"] == true {
        ui.label("Не удалось сохранить состояние фоновой задачи.");
    }
    if let Some(n) = r["completed"].as_u64() {
        ui.weak(format!("Записано результатов · {n}"));
    }
    if r["unresolved"].as_u64().unwrap_or_default() > 0 {
        ui.label("Исход части операций неизвестен. Проверьте /jobs и /diff перед продолжением.");
    }
    if running {
        ui.weak("Действия с подтверждением недоступны.");
    }
    ui.add_enabled_ui(p.available(), |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Обновить").clicked() {
                *quick = Some("/background".into());
            }
            if ui.small_button("Открыть историю").clicked() {
                *quick = Some(format!("/resume {id}"));
            }
            if r["status"]=="interrupted" {
                if r["canContinue"]==true {
                    if let Some(run)=r["run"].as_str(){
                        if ui.small_button("Продолжить в фоне").on_hover_text("Агент продолжит по журналу с учётом текущего и исходного режимов доступа").clicked(){
                            *quick=Some(format!("/background --continue {run}"));
                        }
                    }
                }
                if ui.small_button("Изменения").clicked(){*quick=Some("/diff".into());}
                if ui.small_button("Процессы").clicked(){*quick=Some("/jobs".into());}
            }
            if running {
                if let Some(run) = r["run"].as_str() {
                    let key = ui.make_persistent_id(("stop", run));
                    let confirm = ui.data(|d| d.get_temp::<bool>(key).unwrap_or_default());
                    if ui
                        .small_button(if confirm {
                            "Подтвердить остановку"
                        } else {
                            "Остановить"
                        })
                        .clicked()
                    {
                        if confirm {
                            *quick = Some(format!("/background --stop {run}"));
                        }
                        ui.data_mut(|d| d.insert_temp(key, !confirm));
                    }
                    if confirm && ui.small_button("Назад").clicked() {
                        ui.data_mut(|d| d.remove::<bool>(key));
                    }
                }
            }
        })
    });
}
#[cfg(test)]
mod tests {
    use super::super::{project::Remote, Panel};
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    #[ignore = "tests/rook_background.py"]
    fn background_restart() {
        fn submit(p: &mut Panel, text: &str) {
            p.question = text.into();
            assert!(p.local(None));
            let start = Instant::now();
            while p.project_busy() {
                assert!(start.elapsed() < Duration::from_secs(40), "{}", p.answer);
                p.poll_project(None);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let dir = std::env::var("RTERM_TEST_PROJECT").unwrap();
        let home = std::path::PathBuf::from(std::env::var_os("ROOK_HOME").unwrap());
        assert_eq!(home.join("project"), std::path::PathBuf::from(&dir));
        assert_eq!(
            home.join("ssh"),
            std::path::PathBuf::from(std::env::var_os("RTERM_TEST_ENDPOINT").unwrap())
        );
        let (_tx, cancel) = std::sync::mpsc::channel();
        let profiles: Vec<Remote> = serde_json::from_str(
            &super::super::call(&["acp", "--ssh-profiles"], vec![], &cancel).unwrap(),
        )
        .unwrap();
        for remote in [false, true] {
            let fresh = || {
                let mut p = Panel::default();
                if remote {
                    p.select_remote("lab", profiles.clone());
                } else {
                    p.project = Some(Project {
                        cwd: dir.clone(),
                        ..Default::default()
                    });
                }
                p
            };
            let mut p = fresh();
            submit(&mut p, "/background START_BG");
            let report = |p: &Panel| p.project.as_ref().unwrap().report.clone().expect(&p.answer);
            let session = p.project.as_ref().unwrap().session.clone().unwrap();
            let first = report(&p);
            assert_eq!(first["status"], "running");
            drop(p);
            let mut p = fresh();
            submit(&mut p, &format!("/resume {session}"));
            assert_eq!(
                p.project.as_ref().unwrap().session.as_ref(),
                Some(&session),
                "{}",
                p.answer
            );
            assert_eq!(report(&p)["run"], first["run"]);
            submit(&mut p, "/background DUPLICATE");
            assert!(p.project.as_ref().unwrap().report.is_none(), "{}", p.answer);
            std::fs::write(home.join(format!("release-{remote}")), b"ok").unwrap();
            let wait = |p: &mut Panel, status: &str| {
                for _ in 0..50 {
                    submit(p, "/background");
                    if report(p)["status"] == status {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                panic!("{}", report(p));
            };
            submit(&mut p, "/background");
            for _ in 0..500 {
                p.poll_project(None);
                if p.project.as_ref().unwrap().watch.is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(report(&p)["status"], "finished");
            assert_eq!(report(&p)["tools"], 1);
            submit(&mut p, &format!("/resume {session}"));
            assert!(
                format!(
                    "{} {:?}",
                    p.answer,
                    p.history.iter().map(|t| &t.answer).collect::<Vec<_>>()
                )
                .contains("BACKGROUND_REPLY"),
                "{}",
                p.answer
            );
            submit(&mut p, "/background CANCEL_BG");
            let second = report(&p);
            assert_ne!(first["run"], second["run"]);
            submit(
                &mut p,
                &format!("/background --stop {}", first["run"].as_str().unwrap()),
            );
            submit(&mut p, "/background");
            assert_eq!(report(&p)["status"], "running");
            submit(
                &mut p,
                &format!("/background --stop {}", second["run"].as_str().unwrap()),
            );
            wait(&mut p, "cancelled");
            std::fs::write(home.join(format!("cancel-{remote}")), b"ok").unwrap();
            drop(p);
            for uncertain in [false, true] {
                if remote && uncertain {
                    continue;
                }
                let cli = std::path::PathBuf::from(std::env::var_os("RTERM_ROOK").unwrap());
                assert!(std::process::Command::new(&cli)
                    .args(["daemon", "stop"])
                    .status()
                    .unwrap()
                    .success());
                std::thread::sleep(Duration::from_millis(650));
                let addr = home.join("rookd.addr");
                let _ = std::fs::remove_file(&addr);
                let mut daemon = std::process::Command::new(cli.with_file_name("rookd"))
                    .args(["--workspace", &dir, "--port", "0"])
                    .spawn()
                    .unwrap();
                let start = Instant::now();
                while !addr.exists() {
                    assert!(
                        start.elapsed() < Duration::from_secs(10)
                            && daemon.try_wait().unwrap().is_none()
                    );
                    std::thread::sleep(Duration::from_millis(50));
                }
                let mut p = fresh();
                let marker = home.join("project/uncertain.txt");
                let ready = if uncertain {
                    p.policy = super::super::Policy::Free;
                    submit(&mut p, "/background UNCERTAIN_BG");
                    marker.clone()
                } else {
                    submit(
                        &mut p,
                        if remote {
                            "/background /team @ops CRASH_BG"
                        } else {
                            "/background CRASH_BG"
                        },
                    );
                    home.join(format!("ready-{remote}"))
                };
                let session = p.project.as_ref().unwrap().session.clone().unwrap();
                let first = report(&p);
                let start = Instant::now();
                while !ready.exists() {
                    assert!(start.elapsed() < Duration::from_secs(15), "{}", p.answer);
                    std::thread::sleep(Duration::from_millis(50));
                }
                daemon.kill().unwrap();
                daemon.wait().unwrap();
                drop(p);
                std::fs::write(home.join(format!("killed-{remote}")), b"ok").unwrap();
                let mut p = fresh();
                submit(&mut p, "/resume");
                let project = p.project.as_ref().unwrap();
                assert!(project.browser.as_ref().unwrap().page.details[&session]
                    .contains("Проверить задачу"));
                p.browse_sessions(super::super::sessions::Control::Close, None);
                submit(&mut p, &format!("/resume {session}"));
                let saved = report(&p);
                assert_eq!(saved["status"], "interrupted", "{saved}");
                if uncertain {
                    assert_eq!(saved["canContinue"], false, "{saved}");
                    assert_eq!(saved["unresolved"], 1, "{saved}");
                    submit(
                        &mut p,
                        &format!("/background --continue {}", saved["run"].as_str().unwrap()),
                    );
                    assert!(
                        p.answer.contains("Состояние задачи изменилось"),
                        "{}",
                        p.answer
                    );
                    assert_eq!(std::fs::read_to_string(marker).unwrap(), "once\n");
                    continue;
                }
                if remote {
                    assert_eq!(saved["board"]["notes"][0]["text"], "checked sample");
                    assert_eq!(saved["liveBoard"], false);
                }
                assert_eq!(saved["completed"], if remote { 2 } else { 1 }, "{saved}");
                assert_eq!(saved["canContinue"], true, "{saved}");
                assert_eq!(saved["run"], first["run"]);
                p.policy = super::super::Policy::Free;
                let cmd = format!("/background --continue {}", saved["run"].as_str().unwrap());
                submit(&mut p, &cmd);
                assert_eq!(report(&p)["mode"], "assist");
                if remote {
                    assert_eq!(report(&p)["team"], "ops");
                }
                wait(&mut p, "finished");
                submit(&mut p, &cmd);
                assert!(
                    p.answer.contains("Состояние задачи изменилось"),
                    "{}",
                    p.answer
                );
                submit(&mut p, &format!("/resume {session}"));
                assert!(
                    p.answer.contains("RECOVERED_BG")
                        || p.history.iter().any(|t| t.answer.contains("RECOVERED_BG")),
                    "{}",
                    p.answer
                );
            }
        }
    }
}
