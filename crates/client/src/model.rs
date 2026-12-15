//! What the window knows: the last state of the client, the jobs by server and action, and the
//! things waiting for a job to end. It draws nothing, so it can be tested without a screen.
use crate::i18n::{Lang, error_text};
use crate::state::App;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

/// What a person has typed or ticked for one server.
#[derive(Default)]
pub struct Form {
    pub chosen: BTreeSet<String>,
    pub services: BTreeSet<String>,
    pub programs: BTreeSet<String>,
    pub profile: String,
    pub applied: Option<String>,
    pub needs_confirm: bool,
    pub measured_after: bool,
    pub finished: bool,
}

pub struct Model {
    pub app: Arc<App>,
    pub lang: Lang,
    /// The last `App::snapshot`.
    pub data: Value,
    /// Server id to the time of the check and what it found.
    pub overview: HashMap<u64, (u64, Value)>,
    /// The latest job of each kind on each server: a summary while it runs, the whole job at the end.
    pub jobs: HashMap<(u64, String), Value>,
    /// Whole jobs that have ended, by job id.
    pub ended: HashMap<u64, Value>,
    pub forms: HashMap<u64, Form>,
    fetched: HashSet<u64>,
}

impl Model {
    pub fn new(app: Arc<App>, lang: Lang) -> Self {
        Self {
            data: app.snapshot(),
            app,
            lang,
            overview: HashMap::new(),
            jobs: HashMap::new(),
            ended: HashMap::new(),
            forms: HashMap::new(),
            fetched: HashSet::new(),
        }
    }

    pub fn servers(&self) -> &[Value] {
        self.data["servers"].as_array().map_or(&[], Vec::as_slice)
    }

    pub fn server(&self, id: u64) -> Option<&Value> {
        self.servers().iter().find(|s| s["id"].as_u64() == Some(id))
    }

    pub fn name(&self, id: u64) -> String {
        self.server(id)
            .and_then(|s| s["name"].as_str())
            .unwrap_or_default()
            .to_owned()
    }

    pub fn pending(&self) -> &[Value] {
        self.data["pending"].as_array().map_or(&[], Vec::as_slice)
    }

    pub fn now(&self) -> u64 {
        self.data["now"].as_u64().unwrap_or(0)
    }

    pub fn form(&mut self, id: u64) -> &mut Form {
        self.forms.entry(id).or_insert_with(|| Form {
            profile: "common".into(),
            ..Form::default()
        })
    }

    pub fn job(&self, id: u64, action: &str) -> Option<&Value> {
        self.jobs.get(&(id, action.to_owned()))
    }

    pub fn state_of(&self, id: u64, action: &str) -> &str {
        self.job(id, action)
            .and_then(|j| j["state"].as_str())
            .unwrap_or("")
    }

    pub fn is_busy(&self, id: u64, action: &str) -> bool {
        matches!(self.state_of(id, action), "queued" | "running")
    }

    pub fn any_busy(&self, id: u64) -> bool {
        self.jobs.iter().any(|((server, _), j)| {
            *server == id && matches!(j["state"].as_str(), Some("queued" | "running"))
        })
    }

    /// What a finished job found.
    pub fn result(&self, id: u64, action: &str) -> Option<&Value> {
        let job = self.job(id, action)?;
        (job["state"] == "done").then(|| &job["result"])
    }

    pub fn failed(&self, id: u64, action: &str) -> Option<&Value> {
        let job = self.job(id, action)?;
        (job["state"] == "failed" && job["kind"] != "cancelled").then_some(job)
    }

    /// Starts an action on servers. Nothing is started on any of them if the request is refused.
    pub fn start(
        &mut self,
        action: &str,
        ids: &[u64],
        params: Value,
        consent: &[String],
    ) -> Result<Vec<u64>, String> {
        let body = json!({"action": action, "servers": ids, "params": params, "consent": consent});
        let jobs = self.app.start(&body)?;
        for (server, id) in ids.iter().zip(&jobs) {
            let key = (*server, action.to_owned());
            if self.jobs.get(&key).and_then(|j| j["id"].as_u64()) != Some(*id) {
                self.jobs.insert(
                    key,
                    json!({"id": id, "server": server, "action": action, "state": "queued"}),
                );
            }
        }
        Ok(jobs)
    }

    /// Reads the state again. Returns the jobs that ended since the last call.
    pub fn poll(&mut self) -> Vec<Value> {
        self.data = self.app.snapshot();
        let mut finished = Vec::new();
        let summaries: Vec<Value> = self.data["jobs"].as_array().cloned().unwrap_or_default();
        for summary in summaries {
            let (Some(server), Some(id), Some(action)) = (
                summary["server"].as_u64(),
                summary["id"].as_u64(),
                summary["action"].as_str(),
            ) else {
                continue;
            };
            let key = (server, action.to_owned());
            // A newer job of the same kind is already shown.
            if self
                .jobs
                .get(&key)
                .and_then(|j| j["id"].as_u64())
                .is_some_and(|c| c > id)
            {
                continue;
            }
            if matches!(summary["state"].as_str(), Some("done" | "failed")) {
                if self.fetched.insert(id) {
                    let Some(job) = self.app.job(id) else {
                        continue;
                    };
                    let mut job = serde_json::to_value(&job).unwrap_or(Value::Null);
                    if let Some(error) = job["error"].as_str() {
                        job["error"] = Value::String(error_text(self.lang, error));
                    }
                    self.jobs.insert(key, job.clone());
                    self.ended.insert(id, job.clone());
                    finished.push(job);
                } else if let Some(job) = self.ended.get(&id) {
                    self.jobs.entry(key).or_insert_with(|| job.clone());
                }
            } else {
                self.jobs.insert(key, summary);
            }
        }
        let checked: Vec<(u64, u64)> = self
            .servers()
            .iter()
            .filter_map(|s| Some((s["id"].as_u64()?, s["checked"].as_u64()?)))
            .collect();
        for (id, at) in checked {
            if self.overview.get(&id).map(|o| o.0) != Some(at)
                && let Some(value) = self.app.overview(id)
            {
                self.overview.insert(id, (at, value));
            }
        }
        finished
    }

    pub fn forget(&mut self, id: u64) {
        self.jobs.retain(|(server, _), _| *server != id);
        self.forms.remove(&id);
        self.overview.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        let dir = std::env::temp_dir().join(format!("twc-gui-test-{}", crate::random_hex(6)));
        Model::new(Arc::new(App::new(dir, None)), Lang::En)
    }

    #[test]
    fn an_empty_client_has_no_servers_and_nothing_busy() {
        let m = model();
        assert!(m.servers().is_empty());
        assert!(!m.is_busy(1, "overview"));
        assert!(m.result(1, "overview").is_none());
    }

    #[test]
    fn a_refused_request_leaves_no_job_behind() {
        let mut m = model();
        assert!(m.start("overview", &[42], json!({}), &[]).is_err());
        assert!(m.jobs.is_empty());
    }

    #[test]
    fn a_form_starts_with_the_general_profile() {
        let mut m = model();
        assert_eq!(m.form(1).profile, "common");
    }
}
