//! A project monitor has its own ACP peer. Closing it only stops observation.
//! Local processes belong to the daemon. SSH supervisors retain remote commands.
use super::{acp, project::Project, Policy};
use serde_json::{json, Value};

pub(super) fn running(row: &Value) -> bool {
    row["running"]
        .as_bool()
        .unwrap_or_else(|| row["exit_code"].is_null())
}

#[derive(Default)]
pub(super) struct Monitor {
    pub report: Value,
    pub collapsed: bool,
    pub reconnect: bool,
    pub disconnected: bool,
    explicit: bool,
    pub notice: String,
    pub selected: Option<String>,
    pub stopping: Option<String>,
    worker: Option<acp::Worker>,
}

impl Monitor {
    pub fn running(&self) -> usize {
        if self.disconnected {
            return 0;
        }
        self.rows().iter().filter(|j| running(j)).count()
    }
    pub fn rows(&self) -> &[Value] {
        self.report["jobs"].as_array().map_or(&[], Vec::as_slice)
    }
    pub fn visible(&self) -> bool {
        self.worker.is_some() || !self.rows().is_empty() || !self.notice.is_empty()
    }
    pub fn poll(&mut self) -> bool {
        let mut finished = false;
        while let Some(worker) = &self.worker {
            match worker.events.try_recv() {
                Ok(acp::Event::Report(report)) => {
                    if let Some(rows) = report["jobs"].as_array() {
                        finished |=
                            self.rows().iter().filter(|old| running(old)).any(|old| {
                                rows.iter().any(|r| r["id"] == old["id"] && !running(r))
                            });
                        if self
                            .stopping
                            .as_ref()
                            .is_some_and(|id| !rows.iter().any(|j| j["id"] == *id && running(j)))
                        {
                            self.stopping = None;
                        }
                        self.disconnected = false;
                        self.notice = if rows.is_empty()
                            && (self.explicit || !self.rows().is_empty())
                        {
                            if self.rows().is_empty() {
                                "Нет фоновых процессов"
                            } else {
                                "Список процессов больше недоступен. Проверьте состояние проекта."
                            }
                        } else {
                            ""
                        }
                        .into();
                        self.report = report;
                        self.explicit = false;
                    }
                }
                Ok(acp::Event::JobRetry(delay)) => {
                    self.disconnected = true;
                    self.notice = format!("Нет связи · повторная проверка через {delay} с");
                }
                Ok(acp::Event::Done(result)) => {
                    self.worker = None;
                    self.stopping = None;
                    if let Err(e) = result {
                        self.disconnected = true;
                        self.notice = format!("Наблюдение прервано · {e}");
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.stopping = None;
                    self.disconnected = true;
                    self.notice = "Потеряна связь с владельцем процессов".into();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                _ => {}
            }
        }
        finished
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Control {
    Follow,
    Toggle,
    Refresh,
    Output(usize),
    Stop(usize),
}

impl Project {
    pub fn monitor_jobs(&mut self, control: Control, policy: Policy, wake: Option<crate::Waker>) {
        let Some(id) = self.session.clone() else {
            return;
        };
        let m = &mut self.jobs;
        if control == Control::Toggle {
            m.collapsed = !m.collapsed;
            return;
        }
        if control == Control::Refresh {
            m.collapsed = false;
            m.explicit = true;
        }
        if m.stopping.is_some() {
            return;
        }
        let mut args = json!({"sessionId":id});
        match control {
            Control::Output(index) | Control::Stop(index) => {
                let Some(row) = m.rows().get(index) else {
                    return;
                };
                let Some(key) = row["id"].as_str().map(String::from) else {
                    return;
                };
                if row["session"] != id {
                    return;
                }
                if matches!(control, Control::Stop(_)) {
                    if policy == Policy::ReadOnly || m.disconnected || !running(row) {
                        return;
                    }
                    args["stop"] = json!(key);
                    m.stopping = Some(key);
                } else if m.selected.as_ref() == Some(&key) {
                    m.selected = None;
                } else {
                    m.selected = Some(key);
                }
            }
            Control::Follow | Control::Refresh => {}
            Control::Toggle => unreachable!(),
        }
        args["output"] = json!(m.selected);
        m.notice = "Обновление…".into();
        m.worker = Some(acp::start(
            self.cwd.clone(),
            self.remote.clone(),
            Some(id),
            acp::Request::Jobs(args),
            wake,
        ));
    }
}

impl super::Panel {
    pub(crate) fn control_job(&mut self, control: Control, wake: Option<crate::Waker>) {
        if let Some(p) = self.project.as_mut() {
            p.monitor_jobs(control, self.policy, wake);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Panel;
    use super::*;
    use std::time::{Duration, Instant};

    fn panel(cwd: &str) -> Panel {
        Panel {
            policy: Policy::Free,
            project: Some(Project {
                cwd: cwd.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }
    fn monitor(p: &Panel) -> &Monitor {
        &p.project.as_ref().unwrap().jobs
    }
    fn wait(p: &mut Panel, condition: impl Fn(&Panel) -> bool) {
        let now = Instant::now();
        while !condition(p) {
            p.poll_project(None);
            let project = p.project.as_mut().unwrap();
            assert!(project.permissions.is_empty(), "unexpected permission");
            assert!(
                now.elapsed() < Duration::from_secs(18),
                "{} {:?} {} {}",
                p.answer,
                project.tasks,
                project.jobs.notice,
                project.jobs.report
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn submit(p: &mut Panel, text: &str) {
        p.question = text.into();
        assert!(p.local(None));
        wait(p, |p| !p.project_busy());
    }

    #[test]
    fn readonly_and_stale_owner_cannot_stop_a_job() {
        let mut p = panel(".");
        let project = p.project.as_mut().unwrap();
        project.session = Some("abc".into());
        project.jobs.report =
            json!({"jobs":[{"id":"job-1","session":"abc"},{"id":"job-2","session":"def"}]});
        project.monitor_jobs(Control::Stop(0), Policy::ReadOnly, None);
        project.monitor_jobs(Control::Stop(1), Policy::Free, None);
        project.monitor_jobs(Control::Stop(2), Policy::Free, None);
        assert!(project.jobs.worker.is_none());
    }

    #[test]
    #[ignore = "run with tests/rook_ssh_rewind.py"]
    fn remote_rewind_round_trip() {
        use super::super::timeline::Mode;
        let endpoint = std::path::PathBuf::from(std::env::var_os("RTERM_TEST_ENDPOINT").unwrap());
        assert_eq!(
            endpoint,
            std::path::PathBuf::from(std::env::var_os("ROOK_HOME").unwrap()).join("ssh")
        );
        let ssh = |command: &str| {
            let r = std::process::Command::new(&endpoint)
                .args(["fixture.invalid", command])
                .output()
                .unwrap();
            assert!(r.status.success(), "{:?}", r);
            String::from_utf8(r.stdout).unwrap()
        };
        let (_tx, cancel) = std::sync::mpsc::channel();
        let data = super::super::call(&["acp", "--ssh-profiles"], Vec::new(), &cancel).unwrap();
        let mut p = Panel::default();
        p.select_remote("lab", serde_json::from_str(&data).unwrap());
        p.set_policy(Policy::Free);
        submit(&mut p, "create base");
        let parent = p.project.as_ref().unwrap().session.clone().unwrap();
        submit(&mut p, "edit twice");
        assert_eq!(ssh("cat /srv/test/note"), "two", "{}", p.answer);
        let preview = |p: &mut Panel, prompt: &str, mode| {
            submit(
                p,
                if prompt == "create base" {
                    "/events from 0"
                } else {
                    "/events"
                },
            );
            let project = p.project.as_mut().unwrap();
            let seq = project
                .timeline
                .as_ref()
                .expect(&p.answer)
                .items
                .iter()
                .find(|e| e.kind == "user" && e.body.contains(prompt))
                .unwrap_or_else(|| {
                    panic!(
                        "missing {prompt} in {:?}",
                        project
                            .timeline
                            .as_ref()
                            .unwrap()
                            .items
                            .iter()
                            .map(|e| (e.seq, &e.kind))
                            .collect::<Vec<_>>()
                    )
                })
                .seq;
            project.select_point(seq, mode);
            p.rewind_project(None);
            wait(p, |p| !p.project_busy());
            p.project.as_ref().unwrap().report.clone().expect(&p.answer)
        };
        let r = preview(&mut p, "edit twice", Mode::Files);
        assert_eq!(r["items"].as_array().unwrap().len(), 2, "{r}");
        assert_eq!(r["items"][0]["state"], "ready");
        assert_eq!(r["items"][1]["state"], "dependent");
        p.project.as_mut().unwrap().report.as_mut().unwrap()["token"] = json!("0".repeat(64));
        p.rewind_project(None);
        wait(&mut p, |p| !p.project_busy());
        assert!(p.answer.contains("История SSH изменилась"), "{}", p.answer);
        assert_eq!(ssh("cat /srv/test/note"), "two");
        preview(&mut p, "edit twice", Mode::Files);
        ssh("printf manual > /srv/test/note");
        p.rewind_project(None);
        wait(&mut p, |p| !p.project_busy());
        assert_eq!(ssh("cat /srv/test/note"), "manual");
        assert!(p.answer.contains("изменились"), "{}", p.answer);
        let r = preview(&mut p, "edit twice", Mode::Files);
        assert_eq!(r["blocked"], true);
        p.rewind_project(None);
        assert!(!p.project_busy());
        ssh("printf two > /srv/test/note");
        preview(&mut p, "edit twice", Mode::Files);
        let lose = endpoint.with_file_name("lose-reply");
        std::fs::write(&lose, []).unwrap();
        p.rewind_project(None);
        wait(&mut p, |p| !p.project_busy());
        assert!(!lose.exists(), "{}", p.answer);
        assert!(p.answer.contains("/diff"), "{}", p.answer);
        assert_eq!(ssh("cat /srv/test/note"), "one");
        drop(p);
        let stopped = std::process::Command::new(std::env::var_os("RTERM_ROOK").unwrap())
            .args(["daemon", "stop"])
            .output()
            .unwrap();
        assert!(stopped.status.success());
        std::thread::sleep(Duration::from_millis(650));
        let mut p = Panel::default();
        p.select_remote("lab", serde_json::from_str(&data).unwrap());
        p.set_policy(Policy::ReadOnly);
        submit(&mut p, &format!("/resume {parent}"));
        submit(&mut p, "/diff");
        let project = p.project.as_ref().unwrap();
        let recovered = &project.report.as_ref().expect(&p.answer)["rewind"];
        assert_eq!(recovered["total"], 2, "{recovered}");
        assert_eq!(recovered["unknown"], 1);
        p.resume_rewind(None);
        assert!(!p.project_busy());
        p.set_policy(Policy::Free);
        submit(&mut p, "/diff");
        p.question = "draft".into();
        p.resume_rewind(None);
        wait(&mut p, |p| !p.project_busy());
        let r = p
            .project
            .as_ref()
            .unwrap()
            .report
            .as_ref()
            .expect(&p.answer);
        assert_eq!(r["confirmed"], 1, "{r}");
        assert_eq!(r["items"].as_array().unwrap().len(), 1);
        assert_eq!(ssh("cat /srv/test/note"), "one");
        p.rewind_project(None);
        wait(&mut p, |p| !p.project_busy());
        assert_eq!(p.question, "draft");
        assert_eq!(ssh("cat /srv/test/note"), "base", "{}", p.answer);
        assert_eq!(p.project.as_ref().unwrap().session.as_ref(), Some(&parent));
        submit(&mut p, "/diff");
        assert!(p
            .project
            .as_ref()
            .unwrap()
            .report
            .as_ref()
            .expect(&p.answer)["rewind"]
            .is_null());
        submit(&mut p, "generate file");
        let calls = &p.project.as_ref().unwrap().tasks;
        assert!(
            calls
                .iter()
                .any(|c| c.facts.as_deref() == Some("Код выхода 0")),
            "{calls:?}"
        );
        assert_eq!(ssh("cat /srv/test/generated"), "result");
        let r = preview(&mut p, "create base", Mode::Both);
        assert_eq!(r["items"].as_array().unwrap().len(), 2);
        assert_eq!(r["items"][0]["operation"], "run");
        assert!(r["items"][0]["preview"]
            .as_str()
            .unwrap()
            .contains("generated"));
        std::fs::write(&lose, b"skip").unwrap();
        p.rewind_project(None);
        wait(&mut p, |p| !p.project_busy());
        assert!(!lose.exists(), "{}", p.answer);
        assert_eq!(p.project.as_ref().unwrap().session.as_ref(), Some(&parent));
        ssh("test ! -e /srv/test/note && test ! -e /srv/test/generated");
        submit(&mut p, "/diff");
        let saved = &p
            .project
            .as_ref()
            .unwrap()
            .report
            .as_ref()
            .expect(&p.answer)["rewind"];
        assert_eq!(saved["confirmed"], 1);
        assert_eq!(saved["unknown"], 1);
        assert_eq!(saved["branch"], true);
        p.resume_rewind(None);
        wait(&mut p, |p| !p.project_busy());
        let r = p
            .project
            .as_ref()
            .unwrap()
            .report
            .as_ref()
            .expect(&p.answer);
        assert_eq!(r["confirmed"], 2, "{r}");
        assert_eq!(r["items"], json!([]));
        p.rewind_project(None);
        wait(&mut p, |p| !p.project_busy());
        assert_ne!(
            p.project.as_ref().unwrap().session.as_ref(),
            Some(&parent),
            "{}",
            p.answer
        );
        ssh("test ! -e /srv/test/note && test ! -e /srv/test/generated");
    }

    #[test]
    #[ignore = "run with tests/rook_ssh_jobs.py"]
    fn remote_jobs_round_trip() {
        let (_tx, cancel) = std::sync::mpsc::channel();
        let data = super::super::call(&["acp", "--ssh-profiles"], Vec::new(), &cancel).unwrap();
        let profiles: Vec<super::super::project::Remote> = serde_json::from_str(&data).unwrap();
        let remote = || {
            let mut p = Panel::default();
            p.select_remote("lab", profiles.clone());
            p.set_policy(Policy::Free);
            p
        };
        let mut p = remote();
        submit(&mut p, "Start test job in background");
        let calls = &p.project.as_ref().unwrap().tasks;
        assert!(
            calls
                .iter()
                .any(|c| c.facts.as_deref() == Some("В момент ответа процесс работал")),
            "{calls:?}"
        );
        assert!(p.answer.contains("started"), "{}", p.answer);
        wait(&mut p, |p| monitor(p).running() == 1);
        let id = p.project.as_ref().unwrap().session.clone().unwrap();
        drop(p);
        // Only the isolated daemon started in the test fixture may be stopped.
        let home = std::path::PathBuf::from(std::env::var_os("ROOK_HOME").unwrap());
        assert_eq!(
            home.join("ssh"),
            std::path::PathBuf::from(std::env::var_os("RTERM_TEST_ENDPOINT").unwrap())
        );
        let daemon = |verb: &str| {
            std::process::Command::new(std::env::var_os("RTERM_ROOK").unwrap())
                .args(["daemon", verb])
                .output()
                .unwrap()
        };
        assert!(daemon("stop").status.success());
        std::thread::sleep(Duration::from_millis(650));
        let mut other = remote();
        submit(&mut other, "New session");
        submit(&mut other, "/jobs");
        wait(&mut other, |p| monitor(p).worker.is_none());
        assert_eq!(monitor(&other).report["jobs"], json!([]));
        drop(other);
        let mut p = remote();
        submit(&mut p, &format!("/resume {id}"));
        wait(&mut p, |p| monitor(p).running() == 1);
        p.question = "черновик".into();
        let offline = home.join("offline");
        std::fs::write(&offline, []).unwrap();
        p.control_job(Control::Output(0), None);
        wait(&mut p, |p| monitor(p).disconnected);
        assert!(
            monitor(&p).notice.contains("повторная"),
            "{}",
            monitor(&p).notice
        );
        std::fs::remove_file(offline).unwrap();
        wait(&mut p, |p| {
            monitor(p).report["detail"]["output"]
                .as_str()
                .is_some_and(|s| s.contains("ready"))
        });
        p.set_policy(Policy::ReadOnly);
        p.control_job(Control::Stop(0), None);
        assert!(monitor(&p).stopping.is_none());
        p.set_policy(Policy::Free);
        p.control_job(Control::Stop(0), None);
        wait(&mut p, |p| monitor(p).worker.is_none());
        assert_eq!(
            monitor(&p).rows()[0]["interrupted"],
            true,
            "{}",
            monitor(&p).notice
        );
        assert_eq!(monitor(&p).running(), 0);
        assert_eq!(p.question, "черновик");
        submit(&mut p, "/diff");
        p.review_remote(0, false, None);
        wait(&mut p, |p| !p.project_busy());
        let report = p.project.as_ref().unwrap().report.as_ref().unwrap();
        assert_eq!(report["details"]["execution"]["interrupted"], true);
        assert!(report["details"]["preview"]
            .as_str()
            .unwrap()
            .contains("change"));
        p.review_remote(0, true, None);
        wait(&mut p, |p| !p.project_busy());
        submit(&mut p, "Start another test job in background");
        wait(&mut p, |p| monitor(p).running() == 1);
        p.control_job(Control::Output(1), None);
        wait(&mut p, |p| monitor(p).worker.is_none());
        let m = monitor(&p);
        assert_eq!(m.running(), 0);
        assert_eq!(m.rows()[1]["exit_code"], 29, "{}", m.report);
        assert!(m.report["detail"]["output"]
            .as_str()
            .unwrap()
            .contains("failed-step"));
        submit(&mut p, "/jobs");
        wait(&mut p, |p| monitor(p).worker.is_none());
        assert_eq!(monitor(&p).rows()[1]["exit_code"], 29);

        use super::super::timeline::Mode;
        p.set_policy(Policy::ReadOnly);
        submit(&mut p, "/events");
        let page = p
            .project
            .as_ref()
            .unwrap()
            .timeline
            .as_ref()
            .expect(&p.answer);
        let seq = page
            .items
            .iter()
            .find(|e| e.kind == "user" && e.body.contains("Start another test"))
            .unwrap()
            .seq;
        submit(&mut p, &format!("/events from {seq}"));
        let project = p.project.as_mut().unwrap();
        assert_eq!(project.timeline.as_ref().unwrap().items[0].seq, seq);
        project.select_point(seq + 1000, Mode::Both);
        assert!(project.rewind.is_none());
        project.select_point(seq, Mode::Chat);
        p.rewind_project(None);
        assert!(!p.project_busy());
        p.set_policy(Policy::Free);
        assert!(p.project.as_ref().unwrap().rewind.is_none());
        submit(&mut p, "/events");
        p.project.as_mut().unwrap().select_point(seq, Mode::Chat);
        p.question = "оставить черновик".into();
        p.rewind_project(None);
        wait(&mut p, |p| !p.project_busy());
        assert_eq!(p.question, "оставить черновик");
        let branch = p.project.as_ref().unwrap().session.clone().unwrap();
        assert_ne!(branch, id, "{}", p.answer);
        submit(&mut p, "/events");
        let page = p
            .project
            .as_ref()
            .unwrap()
            .timeline
            .as_ref()
            .expect(&p.answer);
        assert!(page.items.iter().any(|e| e.body.contains("Start test job")));
        assert!(!page
            .items
            .iter()
            .any(|e| e.body.contains("Start another test")));
        submit(&mut p, "/diff");
        assert_eq!(
            p.project
                .as_ref()
                .unwrap()
                .report
                .as_ref()
                .expect(&p.answer)["receipts"],
            json!([])
        );
        submit(&mut p, &format!("/resume {id}"));
        submit(&mut p, "/diff");
        assert_eq!(
            p.project
                .as_ref()
                .unwrap()
                .report
                .as_ref()
                .expect(&p.answer)["receipts"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        submit(&mut p, &format!("/events before {seq}"));
        let page = p
            .project
            .as_ref()
            .unwrap()
            .timeline
            .as_ref()
            .expect(&p.answer);
        assert!(page.items.iter().all(|e| e.seq < seq));
        assert!(page.items.iter().any(|e| e.body.contains("Start test job")));
    }

    #[test]
    #[ignore = "run with tests/rook_jobs.py"]
    fn background_jobs_round_trip() {
        let cwd = std::env::var("RTERM_TEST_PROJECT").unwrap();
        let mut p = panel(&cwd);
        submit(&mut p, "Start the two test jobs");
        assert!(p.answer.contains("jobs-ready"), "{}", p.answer);
        wait(&mut p, |p| monitor(p).running() == 2);
        let id = p.project.as_ref().unwrap().session.clone().unwrap();
        std::fs::write(
            std::path::Path::new(&cwd).parent().unwrap().join("owner"),
            &id,
        )
        .unwrap();
        drop(p);
        let mut other = panel(&cwd);
        submit(&mut other, "Separate session");
        submit(&mut other, "/jobs");
        wait(&mut other, |p| monitor(p).worker.is_none());
        assert_eq!(monitor(&other).report["jobs"], json!([]));
        let mut p = panel(&cwd);
        submit(&mut p, &format!("/resume {id}"));
        p.question = "draft".into();
        wait(&mut p, |p| monitor(p).running() == 2);
        let index = |p: &Panel, word: &str| {
            monitor(p)
                .rows()
                .iter()
                .position(|r| r["label"].as_str().unwrap().contains(word))
                .unwrap()
        };
        let a = index(&p, "first");
        let b = index(&p, "second");
        p.control_job(Control::Output(b), None);
        wait(&mut p, |p| {
            monitor(p).report["detail"]["output"]
                .as_str()
                .is_some_and(|s| s.contains("second"))
        });
        let n = monitor(&p).report["detail"]["output"]
            .as_str()
            .unwrap()
            .len();
        p.control_job(Control::Stop(a), None);
        wait(&mut p, |p| {
            monitor(p).running() == 1
                && monitor(p).report["detail"]["output"]
                    .as_str()
                    .unwrap()
                    .len()
                    > n
        });
        assert!(monitor(&p).rows()[a]["exit_code"].is_number());
        assert!(monitor(&p).rows()[b]["exit_code"].is_null());
        assert_eq!(p.question, "draft");
        assert!(!p.busy());
        submit(&mut p, "Continue in original session");
        assert!(p.answer.contains("still-running"), "{}", p.answer);
        p.control_job(Control::Stop(b), None);
        wait(&mut p, |p| monitor(p).running() == 0);
        assert!(monitor(&p).rows()[b]["exit_code"].is_number());
    }
}
