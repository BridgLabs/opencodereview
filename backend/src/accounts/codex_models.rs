//! The models each ChatGPT account's plan offers, as `codex debug models` lists them with its
//! sign-in, kept beside the sign-in as `codex/models.json` for the server only: runners never
//! receive it. A list is read at sign-in, again once it is an hour old, and on Refresh models.
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use crate::providers::opencode_catalogue::Model;

const FRESH: Duration = Duration::from_secs(3600);

fn path(root: &Path, id: i64) -> std::path::PathBuf {
    root.join(id.to_string()).join("codex/models.json")
}

/// Reads the models of the ChatGPT account `id` with its sign-in and stores them. Codex renews an
/// old sign-in when it starts; the renewed one is kept unless a review stored a newer one meanwhile.
pub(crate) fn refresh(id: i64) -> Result<(), String> {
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
/// hour old. An account already being refreshed is left to that refresh.
pub(crate) fn refresh_stale(ids: &[i64]) {
    static RUNNING: Mutex<Option<HashSet<i64>>> = Mutex::new(None);
    let root = super::root();
    for id in ids.iter().copied().filter(|id| stale(&root, *id, SystemTime::now())) {
        {
            let mut running = RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if !running.get_or_insert_with(HashSet::new).insert(id) {
                continue;
            }
        }
        std::thread::spawn(move || {
            let _ = refresh(id);
            let mut running = RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            running.get_or_insert_with(HashSet::new).remove(&id);
        });
    }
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
        let listed = fs::read_to_string(path(root, *id))
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|value| serde_json::from_value::<Vec<Model>>(value["models"].clone()).ok())
            .unwrap_or_default();
        for model in listed {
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
        // A list is read again once it is an hour old, and when there is none.
        let now = SystemTime::now();
        assert!(!stale(&root, 1, now));
        assert!(stale(&root, 1, now + FRESH));
        assert!(stale(&root, 4, now));
        let _ = fs::remove_dir_all(&root);
    }
}
