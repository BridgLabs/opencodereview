//! Codex's models, read from `codex debug models` instead of a list in the source. With a signed-in
//! ChatGPT account the CLI asks OpenAI for the models that account's plan offers; without one it
//! prints the catalogue bundled with the pinned CLI.
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::providers::opencode_catalogue::{name_ok, Model};

/// The choice that leaves the model to Codex: no `-m` reaches the CLI.
pub(crate) const DEFAULT_MODEL: &str = "default";
/// Efforts Codex lists that a review can't use. `persistent` gives the model a 24-hour turn
/// budget and asks it to keep taking on follow-up work beyond the request; a review stage has a
/// fixed time limit and a fixed task, so it would only be cut off.
const UNUSABLE_EFFORTS: &[&str] = &["persistent"];
/// The efforts of "Codex default" when no catalogue could be read.
const FALLBACK_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];
/// The catalogue carries each model's instructions, so it runs to about a megabyte.
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);
/// After a failed read of the bundled catalogue, the next one waits this long.
const RETRY: Duration = Duration::from_secs(300);

fn effort_ok(effort: &str) -> bool {
    name_ok(effort, 32) && !UNUSABLE_EFFORTS.contains(&effort)
}

/// Whether `model` and `effort` are shaped like a catalogue choice. Runners, which have no
/// account's catalogue, check only this; the server checks the catalogue itself.
pub(crate) fn shape_ok(model: &str, effort: &str) -> bool {
    name_ok(model, 100) && (effort.is_empty() || effort_ok(effort))
}

/// The models a review can pick from `codex debug models` output: the ones Codex lists in its own
/// picker (`visibility: list`), in its priority order, without the efforts a review can't use.
pub(crate) fn parse(catalogue: &Value) -> Vec<Model> {
    let mut listed = catalogue["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["visibility"] == "list")
        .collect::<Vec<_>>();
    listed.sort_by_key(|model| model["priority"].as_i64().unwrap_or(i64::MAX));
    let mut models: Vec<Model> = Vec::new();
    for model in listed {
        let Some(id) = model["slug"]
            .as_str()
            .filter(|id| name_ok(id, 100) && *id != DEFAULT_MODEL)
        else {
            continue;
        };
        if models.iter().any(|known| known.id == id) {
            continue;
        }
        let label = model["display_name"]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty() && name.len() <= 80 && !name.chars().any(char::is_control))
            .unwrap_or(id);
        let mut efforts: Vec<String> = Vec::new();
        for effort in model["supported_reasoning_levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|level| level["effort"].as_str())
        {
            if effort_ok(effort) && !efforts.iter().any(|known| known == effort) {
                efforts.push(effort.to_string());
            }
        }
        let default_effort = default_effort(&efforts, model["default_reasoning_level"].as_str());
        models.push(Model {
            id: id.to_string(),
            label: label.to_string(),
            efforts,
            default_effort,
        });
    }
    models
}

fn default_effort(efforts: &[String], preferred: Option<&str>) -> String {
    let pick = |effort: &str| efforts.iter().any(|known| known == effort).then(|| effort.to_string());
    preferred
        .and_then(pick)
        .or_else(|| pick("medium"))
        .or_else(|| efforts.first().cloned())
        .unwrap_or_default()
}

/// `listed` after "Codex default", which takes the efforts every listed model takes, since Codex
/// may pick any of them; when they share none, it takes none and Codex picks the effort too.
pub(crate) fn with_default(listed: Vec<Model>) -> Vec<Model> {
    let mut efforts = listed.first().map(|model| model.efforts.clone()).unwrap_or_default();
    efforts.retain(|effort| listed.iter().all(|model| model.efforts.contains(effort)));
    if listed.is_empty() {
        efforts = FALLBACK_EFFORTS.iter().map(|effort| effort.to_string()).collect();
    }
    let default_effort = default_effort(&efforts, Some("medium"));
    let mut models = vec![Model {
        id: DEFAULT_MODEL.into(),
        label: "Codex default".into(),
        efforts,
        default_effort,
    }];
    models.extend(listed);
    models
}

/// The catalogue bundled with this image's Codex CLI, read once: the list offered before any
/// ChatGPT account has one of its own. Empty where the CLI isn't installed (tests).
pub(crate) fn bundled() -> Vec<Model> {
    static BUNDLED: Mutex<Bundled> = Mutex::new(Bundled::Unread(None));
    if cfg!(test) {
        return Vec::new();
    }
    read_once(&BUNDLED, Instant::now(), || {
        let home = std::env::temp_dir().join(format!("ocr-codex-catalogue-{}", crate::sandbox::secret()?));
        let models = private_dir(&home).and_then(|()| read(&home, true));
        let _ = std::fs::remove_dir_all(&home);
        models
    })
}

/// The bundled catalogue, or when the last failed read of it was.
enum Bundled {
    Unread(Option<Instant>),
    Read(Vec<Model>),
}

/// `cache`'s catalogue, read with `read` until it succeeds once, at most every `RETRY`.
fn read_once(cache: &Mutex<Bundled>, now: Instant, read: impl FnOnce() -> Result<Vec<Model>, String>) -> Vec<Model> {
    let mut cache = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match &*cache {
        Bundled::Read(models) => return models.clone(),
        Bundled::Unread(Some(failed)) if now.saturating_duration_since(*failed) < RETRY => return Vec::new(),
        Bundled::Unread(_) => {}
    }
    match read() {
        Ok(models) => {
            *cache = Bundled::Read(models.clone());
            models
        }
        Err(_) => {
            *cache = Bundled::Unread(Some(now));
            Vec::new()
        }
    }
}

pub(crate) fn private_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Runs `codex debug models` with `home` as its Codex home, which holds the account's `auth.json`
/// when there is one; `bundled` skips asking OpenAI. The output goes to a file in `home`, so a
/// large catalogue never fills a pipe.
pub(crate) fn read(home: &Path, bundled: bool) -> Result<Vec<Model>, String> {
    let output = home.join("catalogue.json");
    let file = std::fs::File::create(&output).map_err(|error| error.to_string())?;
    let mut command = Command::new("codex");
    command.args(["debug", "models"]);
    if bundled {
        command.arg("--bundled");
    }
    command
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", home)
        .env("CODEX_HOME", home)
        .env("NO_COLOR", "1")
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start the Codex CLI: {error}"))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > TIMEOUT => {
                crate::review::kill_tree(child.id(), &mut child);
                return Err("Codex took too long to list its models".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => return Err(error.to_string()),
        }
    };
    if !status.success() {
        return Err("Codex could not list its models".into());
    }
    let mut raw = Vec::new();
    std::fs::File::open(&output)
        .and_then(|file| file.take(MAX_BYTES).read_to_end(&mut raw))
        .map_err(|error| error.to_string())?;
    let catalogue = serde_json::from_slice::<Value>(&raw).map_err(|_| "Codex's model list is not valid JSON")?;
    let models = parse(&catalogue);
    if models.is_empty() {
        return Err("Codex listed no models".into());
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(slug: &str, priority: i64, visibility: &str, efforts: &[&str], default: &str) -> Value {
        json!({
            "slug": slug,
            "display_name": slug.to_uppercase(),
            "visibility": visibility,
            "priority": priority,
            "default_reasoning_level": default,
            "supported_reasoning_levels": efforts.iter().map(|effort| json!({ "effort": effort })).collect::<Vec<_>>(),
        })
    }

    #[test]
    fn the_catalogue_keeps_listed_models_in_priority_order_without_unusable_efforts() {
        let catalogue = json!({ "models": [
            entry("gpt-6.2-sol", 3, "list", &["low", "medium", "high"], "medium"),
            entry("gpt-6.3-astra", 1, "list", &["low", "medium", "ultra", "persistent"], "low"),
            entry("codex-auto-review", 2, "hide", &["low"], "low"),
            entry("bad model", 4, "list", &["low"], "low"),
            entry("../x", 5, "list", &["low"], "low"),
            entry("default", 6, "list", &["low"], "low"),
            entry("gpt-6.3-astra", 7, "list", &["high"], "high"),
            entry("gpt-5.5", 8, "list", &["Low", "medium"], "xhigh"),
        ]});
        let models = parse(&catalogue);
        assert_eq!(
            models.iter().map(|model| model.id.as_str()).collect::<Vec<_>>(),
            ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-5.5"]
        );
        assert_eq!(models[0].label, "GPT-6.3-ASTRA");
        assert_eq!(models[0].efforts, ["low", "medium", "ultra"]);
        assert_eq!(models[0].default_effort, "low");
        // An effort the model doesn't take is not its default; a malformed one is dropped.
        assert_eq!(models[2].efforts, ["medium"]);
        assert_eq!(models[2].default_effort, "medium");
    }

    #[test]
    fn codex_default_takes_the_efforts_every_model_takes() {
        let models = with_default(parse(&json!({ "models": [
            entry("a", 1, "list", &["low", "medium", "high", "max"], "low"),
            entry("b", 2, "list", &["low", "medium", "high"], "low"),
        ]})));
        assert_eq!(models[0].id, DEFAULT_MODEL);
        assert_eq!(models[0].efforts, ["low", "medium", "high"]);
        assert_eq!(models[0].default_effort, "medium");
        assert_eq!(models.len(), 3);
        // Models that share no effort leave it to Codex.
        let disjoint = with_default(parse(&json!({ "models": [
            entry("a", 1, "list", &["low", "medium"], "low"),
            entry("b", 2, "list", &["high", "xhigh"], "high"),
        ]})));
        assert!(disjoint[0].efforts.is_empty());
        assert_eq!(disjoint[0].default_effort, "");
        // Without a catalogue, Codex default is still offered.
        let alone = with_default(Vec::new());
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].efforts, FALLBACK_EFFORTS);
    }

    #[test]
    fn a_failed_bundled_read_is_tried_again_and_a_good_one_is_kept() {
        let cache = Mutex::new(Bundled::Unread(None));
        let now = Instant::now();
        let models = parse(&json!({ "models": [entry("a", 1, "list", &["low"], "low")] }));
        assert!(read_once(&cache, now, || Err("timed out".into())).is_empty());
        assert!(read_once(&cache, now + RETRY / 2, || panic!("read too soon")).is_empty());
        assert_eq!(read_once(&cache, now + RETRY, || Ok(models.clone())), models);
        assert_eq!(read_once(&cache, now + RETRY * 9, || panic!("read again")), models);
    }

    #[test]
    fn runners_check_only_the_shape() {
        assert!(shape_ok("gpt-6.3-astra", "ultra"));
        assert!(shape_ok("default", ""));
        assert!(!shape_ok("gpt-6.3-astra", "persistent"));
        assert!(!shape_ok("bad model", "low"));
        assert!(!shape_ok("../x", "low"));
        assert!(!shape_ok("gpt", "lo w"));
    }
}
