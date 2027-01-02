//! The models each ChatGPT account's plan offers, as `codex debug models` lists them with its
//! sign-in, kept beside the sign-in as `codex/models.json` for the server only: runners never
//! receive it. A list is read at sign-in, again once it is an hour old, and on Refresh models.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use crate::providers::opencode_catalogue::Model;

const FRESH: Duration = Duration::from_secs(3600);
/// After a failed read, the next one in the background waits this long.
const RETRY: Duration = Duration::from_secs(300);

fn path(root: &Path, id: i64) -> std::path::PathBuf {
    root.join(id.to_string()).join("codex/models.json")
}

/// The reads of the accounts' lists: one at a time for each account, since two that renew the same
/// sign-in would spend its refresh token twice.
struct Reads(Mutex<BTreeMap<i64, Attempt>>, Condvar);

#[derive(Default)]
struct Attempt {
    running: bool,
    /// Why the last read failed and when; None after one that succeeded.
    failed: Option<(Instant, String)>,
}

static READS: Reads = Reads(Mutex::new(BTreeMap::new()), Condvar::new());

/// A read in progress. Dropping it ends the read, even when it panics.
struct Running<'a> {
    reads: &'a Reads,
    id: i64,
    result: Result<(), String>,
}

impl Running<'_> {
    fn run(mut self, read: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        self.result = read();
        self.result.clone()
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let failed = self.result.clone().err().map(|error| (Instant::now(), error));
        self.reads.lock().insert(self.id, Attempt { running: false, failed });
        self.reads.1.notify_all();
    }
}

impl Reads {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<i64, Attempt>> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Starts a read of `id`, or None while another one runs.
    fn start(&self, id: i64) -> Option<Running<'_>> {
        let mut reads = self.lock();
        let attempt = reads.entry(id).or_default();
        if attempt.running {
            return None;
        }
        attempt.running = true;
        Some(Running {
            reads: self,
            id,
            result: Err("Reading the Codex models stopped".into()),
        })
    }

    /// The result of `id`'s read, once it ends.
    fn wait(&self, id: i64) -> Result<(), String> {
        let mut reads = self.lock();
        while reads.get(&id).is_some_and(|attempt| attempt.running) {
            reads = self.1.wait(reads).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        match reads.get(&id).and_then(|attempt| attempt.failed.as_ref()) {
            Some((_, error)) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn failed_recently(&self, id: i64, now: Instant) -> bool {
        self.lock()
            .get(&id)
            .and_then(|attempt| attempt.failed.as_ref())
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) < RETRY)
    }
}

/// Reads and stores the models of the ChatGPT account `id` now, or joins the read already running.
pub(crate) fn refresh(id: i64) -> Result<(), String> {
    match READS.start(id) {
        Some(running) => running.run(|| read(id)),
        None => READS.wait(id),
    }
}

/// [`refresh`] for an account that just signed in: a read already running used its old sign-in, so
/// this one starts after it.
pub(crate) fn refresh_signed_in(id: i64) -> Result<(), String> {
    loop {
        if let Some(running) = READS.start(id) {
            return running.run(|| read(id));
        }
        let _ = READS.wait(id);
    }
}

/// Codex renews an old sign-in when it starts; the renewed one is kept unless a review stored a
/// newer one meanwhile.
fn read(id: i64) -> Result<(), String> {
    if cfg!(test) {
        return Err("Codex's model list is not read in tests".into());
    }
    let raw = fs::read_to_string(super::codex_auth_path(id)).map_err(|_| "Not signed in")?;
    let home = std::env::temp_dir().join(format!("ocr-codex-models-{}", crate::sandbox::secret()?));
    let models = crate::providers::codex_catalogue::private_dir(&home)
        .and_then(|()| fs::write(home.join("auth.json"), &raw).map_err(|error| error.to_string()))
        .and_then(|()| crate::providers::codex_catalogue::read(&home, false));
    if let Ok(renewed) = fs::read_to_string(home.join("auth.json")) {
        let unchanged = fs::read_to_string(super::codex_auth_path(id)).is_ok_and(|stored| stored == raw);
        if renewed != raw && unchanged && crate::providers::codex::validate_auth(&renewed).is_ok() {
            let _ = super::store_codex_auth(id, &renewed);
        }
    }
    let _ = fs::remove_dir_all(&home);
    super::store(
        &path(&super::root(), id),
        id,
        serde_json::json!({ "models": models? }).to_string().as_bytes(),
    )
}

/// Refreshes, each in the background, the lists of the accounts in `ids` that are missing or an
/// hour old, leaving out an account being read or whose last read failed less than `RETRY` ago.
pub(crate) fn refresh_stale(ids: &[i64]) {
    let root = super::root();
    for id in ids.iter().copied() {
        if !stale(&root, id, SystemTime::now()) || READS.failed_recently(id, Instant::now()) {
            continue;
        }
        if let Some(running) = READS.start(id) {
            std::thread::spawn(move || running.run(|| read(id)));
        }
    }
}

/// Whether the ChatGPT account `id` can run `model`: its stored list names it. Codex default runs
/// on every account, and an account without a readable list is not ruled out; its CLI decides.
pub(crate) fn offers(id: i64, model: &str) -> bool {
    offers_under(&super::root(), id, model)
}

fn offers_under(root: &Path, id: i64, model: &str) -> bool {
    model == crate::providers::codex_catalogue::DEFAULT_MODEL
        || stored(root, id).is_none_or(|models| models.iter().any(|listed| listed.id == model))
}

fn stored(root: &Path, id: i64) -> Option<Vec<Model>> {
    let raw = fs::read_to_string(path(root, id)).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
    serde_json::from_value(value["models"].clone()).ok()
}

fn stale(root: &Path, id: i64, now: SystemTime) -> bool {
    fs::metadata(path(root, id))
        .and_then(|metadata| metadata.modified())
        .map_or(true, |modified| {
            now.duration_since(modified).unwrap_or_default() >= FRESH
        })
}

/// The models the ChatGPT accounts `ids` offer together, in the first account's order, without
/// repeats; empty when none of them has a sign-in and a stored list.
pub(crate) fn models(ids: &[i64]) -> Vec<Model> {
    models_under(&super::root(), ids)
}

fn models_under(root: &Path, ids: &[i64]) -> Vec<Model> {
    let mut models: Vec<Model> = Vec::new();
    for id in ids {
        let signed_in = fs::read_to_string(root.join(id.to_string()).join("codex/auth.json"))
            .is_ok_and(|raw| crate::providers::codex::validate_auth(&raw).is_ok());
        if !signed_in {
            continue;
        }
        for model in stored(root, *id).unwrap_or_default() {
            let usable = crate::providers::codex_catalogue::shape_ok(&model.id, "")
                && model.id != crate::providers::codex_catalogue::DEFAULT_MODEL
                && model
                    .efforts
                    .iter()
                    .all(|effort| crate::providers::codex_catalogue::shape_ok(&model.id, effort));
            if usable && !models.iter().any(|known| known.id == model.id) {
                models.push(model);
            }
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_lists_join_the_signed_in_accounts() {
        let root = std::env::temp_dir().join(format!("ocr-codex-models-test-{}", crate::sandbox::secret().unwrap()));
        let account = |id: i64, auth: &str, models: &str| {
            let directory = root.join(id.to_string()).join("codex");
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("auth.json"), auth).unwrap();
            fs::write(directory.join("models.json"), models).unwrap();
        };
        let auth = r#"{"tokens":{"refresh_token":"r"}}"#;
        let model = |id: &str, efforts: &str| {
            format!(r#"{{"id":"{id}","label":"{id}","efforts":{efforts},"default_effort":"low"}}"#)
        };
        account(
            1,
            auth,
            &format!(
                r#"{{"models":[{},{}]}}"#,
                model("gpt-6.3-astra", r#"["low"]"#),
                model("gpt-5.5", r#"["low"]"#)
            ),
        );
        account(
            2,
            auth,
            &format!(
                r#"{{"models":[{},{},{},{}]}}"#,
                model("gpt-5.5", r#"["low"]"#),
                model("gpt-6-luna", r#"["low"]"#),
                model("bad id", r#"["low"]"#),
                model("gpt-x", r#"["persistent"]"#)
            ),
        );
        account(
            3,
            "{}",
            &format!(r#"{{"models":[{}]}}"#, model("signed-out", r#"["low"]"#)),
        );
        let ids = |models: Vec<Model>| models.into_iter().map(|model| model.id).collect::<Vec<_>>();
        assert_eq!(
            ids(models_under(&root, &[1, 2, 3, 4])),
            ["gpt-6.3-astra", "gpt-5.5", "gpt-6-luna"]
        );
        assert!(models_under(&root, &[3]).is_empty());
        // An account runs only the models its own list names; one without a list is not ruled out.
        assert!(offers_under(&root, 2, "gpt-6-luna"));
        assert!(!offers_under(&root, 1, "gpt-6-luna"));
        assert!(offers_under(&root, 1, "default"));
        assert!(offers_under(&root, 4, "gpt-6-luna"));
        // A list is read again once it is an hour old, and when there is none.
        let now = SystemTime::now();
        assert!(!stale(&root, 1, now));
        assert!(stale(&root, 1, now + FRESH));
        assert!(stale(&root, 4, now));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn one_read_runs_per_account_and_a_failed_one_waits_before_the_next() {
        let reads = Reads(Mutex::new(BTreeMap::new()), Condvar::new());
        let running = reads.start(1).unwrap();
        assert!(reads.start(1).is_none());
        assert!(reads.start(2).is_some());
        // Another caller joins the running read and gets its result.
        std::thread::scope(|scope| {
            let joined = scope.spawn(|| reads.wait(1));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!joined.is_finished());
            assert_eq!(running.run(|| Err("unreachable".into())), Err("unreachable".into()));
            assert_eq!(joined.join().unwrap(), Err("unreachable".into()));
        });
        let now = Instant::now();
        assert!(reads.failed_recently(1, now));
        assert!(!reads.failed_recently(1, now + RETRY));
        // A read that succeeds clears the failure.
        assert_eq!(reads.start(1).unwrap().run(|| Ok(())), Ok(()));
        assert!(!reads.failed_recently(1, now));
        assert_eq!(reads.wait(1), Ok(()));
    }
}
