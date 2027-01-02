//! The model and reasoning effort each provider reviews with. Settings keep one choice per
//! provider, so a review that moves to another provider's account uses that provider's choice.

const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Claude's family aliases, the first the default. `claude --model opus` runs the newest Opus, so
/// a new Claude model needs no release; Settings also takes an exact model id (`claude_model_ok`).
const CLAUDE: &[(&str, &str)] = &[
    ("opus", "Opus (latest)"),
    ("sonnet", "Sonnet (latest)"),
    ("haiku", "Haiku (latest)"),
];

fn claude_model(id: &str, label: String) -> Model {
    Model {
        id: id.to_string(),
        label,
        efforts: CLAUDE_EFFORTS.iter().map(|effort| effort.to_string()).collect(),
        default_effort: "medium".into(),
    }
}

fn claude_models() -> Vec<Model> {
    CLAUDE
        .iter()
        .map(|(id, label)| claude_model(id, label.to_string()))
        .collect()
}

/// Whether `model` can be passed to `claude --model` as an exact model id: a plain lowercase name
/// (`claude-opus-5-6`), never a path, an option or anything with spaces.
pub(crate) fn claude_model_ok(model: &str) -> bool {
    crate::providers::opencode_catalogue::name_ok(model, 100) && model.starts_with(|c: char| c.is_ascii_alphanumeric())
}

/// "Opus 5.6" for `claude-opus-5-6` (or a dated `claude-opus-4-1-20250805`), the alias's label
/// for an alias, and the id itself for any other name.
pub(crate) fn claude_label(model: &str) -> String {
    if let Some((_, label)) = CLAUDE.iter().find(|(id, _)| *id == model) {
        return label.to_string();
    }
    let mut parts = model.split('-');
    let family = match (parts.next(), parts.next()) {
        (Some("claude"), Some(family)) if !family.is_empty() && family.bytes().all(|b| b.is_ascii_lowercase()) => {
            family
        }
        _ => return model.to_string(),
    };
    let rest = parts.collect::<Vec<_>>();
    let version = rest
        .iter()
        .take_while(|part| (1..=2).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
        .copied()
        .collect::<Vec<_>>();
    let dated = rest[version.len()..]
        .iter()
        .all(|part| part.len() == 8 && part.bytes().all(|b| b.is_ascii_digit()));
    if version.is_empty() || rest.len() > version.len() + 1 || !dated {
        return model.to_string();
    }
    format!(
        "{}{} {}",
        family[..1].to_ascii_uppercase(),
        &family[1..],
        version.join(".")
    )
}

pub(crate) const PROVIDERS: &[(&str, &str)] = &[
    ("claude", "Claude"),
    ("codex", "ChatGPT"),
    ("opencode", "OpenCode"),
    ("cursor", "Cursor"),
];

/// A model `provider` reviews with: Claude's aliases above, Codex's catalogue, OpenCode's lists
/// on opencode.ai or a Cursor account's list.
pub(crate) type Model = crate::providers::opencode_catalogue::Model;

/// What a provider's model list depends on, or None without an account it applies to: for
/// OpenCode, the plans of the accounts reviews can run on (`Database::opencode_plans`); for Codex
/// and Cursor, the ids of those accounts (`Database::engine_plans`), whose plans list the models.
/// Claude's list depends on nothing.
pub(crate) type Plans = Option<Vec<String>>;

/// `provider`'s models, the default first. OpenCode's come from opencode.ai and are empty while
/// its list can't be read.
pub(crate) fn models(provider: &str, plans: &Plans) -> Vec<Model> {
    match provider {
        "claude" => claude_models(),
        "codex" => codex_models(plans),
        "opencode" => opencode_models(plans, true),
        "cursor" => cursor_models(plans),
        _ => vec![],
    }
}

fn account_ids(accounts: &Plans) -> Vec<i64> {
    accounts
        .iter()
        .flatten()
        .filter_map(|id| id.parse::<i64>().ok())
        .collect()
}

/// "Codex default", then the models the ChatGPT accounts in `accounts` offer, as `codex debug
/// models` listed them with each sign-in; before any account has a list, the catalogue bundled
/// with the CLI.
fn codex_models(accounts: &Plans) -> Vec<Model> {
    let listed = crate::accounts::codex_models::models(&account_ids(accounts));
    let listed = if listed.is_empty() {
        crate::providers::codex_catalogue::bundled()
    } else {
        listed
    };
    crate::providers::codex_catalogue::with_default(listed)
}

/// `models` with the current choice `model` added when it is not among them: an exact Claude
/// model id typed in Settings, so the picker can show it selected.
pub(crate) fn with_choice(provider: &str, mut models: Vec<Model>, model: &str) -> Vec<Model> {
    if provider == "claude" && claude_model_ok(model) && !models.iter().any(|entry| entry.id == model) {
        models.push(claude_model(model, claude_label(model)));
    }
    models
}

/// The models the Cursor accounts in `accounts` offer, as `cursor-agent models` listed them when
/// each signed in. Cursor models take no separate effort: variants are models of their own.
fn cursor_models(accounts: &Plans) -> Vec<Model> {
    crate::accounts::cursor_models(&account_ids(accounts))
        .into_iter()
        .map(|model| Model {
            id: model.id,
            label: model.label,
            efforts: vec![],
            default_effort: String::new(),
        })
        .collect()
}

/// OpenCode's models that `plans` pay for: Go models need a workspace with Go, Zen models one with
/// Zen. Without an OpenCode account nothing runs on its models, so opencode.ai is not asked and
/// the list is the one already read, whole; `refresh` false never asks either.
fn opencode_models(plans: &Plans, refresh: bool) -> Vec<Model> {
    use crate::providers::opencode_catalogue as catalogue;
    let models = if refresh && plans.is_some() {
        catalogue::models().unwrap_or_default()
    } else {
        catalogue::cached()
    };
    paid(models, plans)
}

/// The models of `listed` that `plans` pay for; all of them without an OpenCode account.
fn paid(listed: Vec<Model>, plans: &Plans) -> Vec<Model> {
    let Some(plans) = plans else {
        return listed;
    };
    listed
        .into_iter()
        .filter(|model| {
            crate::providers::opencode_catalogue::plan(&model.id)
                .is_some_and(|plan| plans.iter().any(|known| known == plan))
        })
        .collect()
}

fn first(models: Vec<Model>) -> (String, String) {
    models
        .into_iter()
        .next()
        .map(|model| (model.id, model.default_effort))
        .unwrap_or_default()
}

/// The provider's default model and effort.
pub(crate) fn default_engine(provider: &str, plans: &Plans) -> (String, String) {
    first(models(provider, plans))
}

/// [`default_engine`] without asking opencode.ai: OpenCode's default comes from the list already
/// read, and is empty until one was.
pub(crate) fn default_engine_offline(provider: &str, plans: &Plans) -> (String, String) {
    if provider == "opencode" {
        first(opencode_models(plans, false))
    } else {
        default_engine(provider, plans)
    }
}

fn check(entry: &Model, effort: &str) -> Result<(String, String), String> {
    let effort = if effort.is_empty() {
        entry.default_effort.as_str()
    } else {
        effort
    };
    if entry.efforts.is_empty() && effort.is_empty() || entry.efforts.iter().any(|known| known == effort) {
        Ok((entry.id.clone(), effort.to_string()))
    } else {
        Err(format!("{} doesn't take a {effort} effort", entry.label))
    }
}

/// Checks `model` and `effort` for `provider` and returns them, an empty effort becoming the
/// model's default. Without an OpenCode account, or while OpenCode's list can't be read, an
/// OpenCode choice is checked only for its shape, as runners do.
pub(crate) fn resolve(provider: &str, model: &str, effort: &str, plans: &Plans) -> Result<(String, String), String> {
    // Without a Cursor account's list, a Cursor choice is checked for its shape, as runners do.
    if provider == "cursor" && models(provider, plans).is_empty() {
        return cursor_shape(model, effort);
    }
    if provider == "opencode" {
        if plans.is_none() {
            return checked_shape(model, effort);
        }
        if let Err(error) = crate::providers::opencode_catalogue::models() {
            return checked_shape(model, effort).map_err(|_| error);
        }
    }
    let entry = models(provider, plans)
        .into_iter()
        .find(|entry| entry.id == model)
        .or_else(|| (provider == "claude" && claude_model_ok(model)).then(|| claude_model(model, claude_label(model))))
        .ok_or_else(|| format!("{model} is not a model OpenCodeReview runs on {provider}"))?;
    check(&entry, effort)
}

fn cursor_shape(model: &str, effort: &str) -> Result<(String, String), String> {
    if crate::providers::cursor::model_ok(model) && effort.is_empty() {
        Ok((model.to_string(), String::new()))
    } else {
        Err(format!("{model} is not a Cursor model"))
    }
}

fn checked_shape(model: &str, effort: &str) -> Result<(String, String), String> {
    if crate::providers::opencode_catalogue::selector_ok(model, effort) {
        Ok((model.to_string(), effort.to_string()))
    } else {
        Err(if model.is_empty() {
            "OpenCode's model list could not be read from opencode.ai; try again when it is reachable".to_string()
        } else {
            format!("{model} is not an OpenCode model")
        })
    }
}

/// [`resolve`] for runners, which can't reach opencode.ai or read an account's model list: OpenCode,
/// Codex and Cursor choices, which the server already checked against the lists, are checked for
/// their shape only.
pub(crate) fn resolve_offline(provider: &str, model: &str, effort: &str) -> Result<(String, String), String> {
    if provider == "opencode" {
        checked_shape(model, effort)
    } else if provider == "cursor" {
        cursor_shape(model, effort)
    } else if provider == "codex" {
        // The account's catalogue stays on the server, which checked the choice against it.
        if crate::providers::codex_catalogue::shape_ok(model, effort) {
            Ok((model.to_string(), effort.to_string()))
        } else {
            Err(format!("{model} is not a Codex model"))
        }
    } else {
        resolve(provider, model, effort, &None)
    }
}

/// [`resolve`] for a review that is starting, which must not wait on opencode.ai: an OpenCode
/// choice is checked against the list already read and the plans, so a model the remaining
/// accounts no longer pay for is not kept; only before any list was read is its shape enough.
pub(crate) fn resolve_cached(
    provider: &str,
    model: &str,
    effort: &str,
    plans: &Plans,
) -> Result<(String, String), String> {
    if provider == "opencode" {
        offered(crate::providers::opencode_catalogue::cached(), plans, model, effort)
    } else {
        resolve(provider, model, effort, plans)
    }
}

fn offered(listed: Vec<Model>, plans: &Plans, model: &str, effort: &str) -> Result<(String, String), String> {
    if listed.is_empty() {
        return checked_shape(model, effort);
    }
    let entry = paid(listed, plans)
        .into_iter()
        .find(|entry| entry.id == model)
        .ok_or_else(|| format!("{model} is not an OpenCode model this workspace's plans offer"))?;
    check(&entry, effort)
}

/// "Claude · Opus 5.6 · medium", as reviews show the engine they ran on.
pub(crate) fn label(provider: &str, model: &str, effort: &str) -> String {
    let name = PROVIDERS
        .iter()
        .find(|(id, _)| *id == provider)
        .map_or(provider, |(_, name)| *name);
    let known = match provider {
        "opencode" => crate::providers::opencode_catalogue::cached(),
        "claude" => vec![claude_model(model, claude_label(model))],
        _ => {
            let accounts = crate::accounts::stored_ids().iter().map(i64::to_string).collect();
            models(provider, &Some(accounts))
        }
    };
    let model = known
        .iter()
        .find(|entry| entry.id == model)
        .map_or(model, |entry| entry.label.as_str());
    [name, model, effort]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The settings key holding `provider`'s choice.
pub(crate) fn setting_key(provider: &str) -> String {
    format!("review_engine_{provider}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_provider_defaults_to_a_valid_engine() {
        for provider in ["claude", "codex"] {
            let (model, effort) = default_engine(provider, &None);
            assert_eq!(resolve(provider, &model, &effort, &None).unwrap(), (model, effort));
        }
    }

    #[test]
    fn resolve_rejects_unknown_models_and_efforts() {
        assert_eq!(
            resolve("claude", "sonnet", "", &None).unwrap(),
            ("sonnet".to_string(), "medium".to_string())
        );
        assert!(resolve("claude", "opus", "ultra", &None).is_err());
        // Tests never run the Codex CLI: without a catalogue only Codex default is offered.
        assert!(resolve("codex", "gpt-5.5", "medium", &None).is_err());
        assert!(resolve("codex", "default", "ultra", &None).is_err());
        assert_eq!(
            resolve("codex", "default", "", &None).unwrap(),
            ("default".to_string(), "medium".to_string())
        );
        // Runners check a Codex choice for its shape: the account's catalogue stays on the server.
        assert!(resolve_offline("codex", "gpt-6.3-astra", "ultra").is_ok());
        assert!(resolve_offline("codex", "gpt-6.3-astra", "persistent").is_err());
        assert!(resolve_offline("codex", "../x", "low").is_err());
        // Tests never read opencode.ai, so OpenCode choices are checked for their shape.
        // With or without an OpenCode account.
        for plans in [None, Some(vec!["go".to_string()])] {
            assert_eq!(
                resolve("opencode", "opencode-go/glm-5.3", "high", &plans).unwrap(),
                ("opencode-go/glm-5.3".to_string(), "high".to_string())
            );
            assert!(resolve("opencode", "anthropic/claude-opus-5-5", "", &plans).is_err());
            assert_eq!(default_engine("opencode", &plans), (String::new(), String::new()));
            assert_eq!(
                default_engine_offline("opencode", &plans),
                (String::new(), String::new())
            );
        }
        assert!(resolve_offline("opencode", "opencode/x#y", "").is_err());
        // Without a Cursor account's list, only a plain slug without an effort is a Cursor model.
        assert_eq!(
            resolve("cursor", "auto", "", &None).unwrap(),
            ("auto".to_string(), String::new())
        );
        assert!(resolve("cursor", "auto", "high", &None).is_err());
        assert!(resolve_offline("cursor", "gpt[effort=high]", "").is_err());
        assert!(resolve_offline("cursor", "opencode/glm-5.3", "").is_err());
        assert_eq!(default_engine("cursor", &None), (String::new(), String::new()));
        assert_eq!(default_engine_offline("claude", &None), default_engine("claude", &None));
    }

    #[test]
    fn a_starting_review_keeps_an_opencode_choice_only_while_the_plans_offer_it() {
        let model = |id: &str| Model {
            id: id.into(),
            label: id.into(),
            efforts: vec!["low".into(), "high".into()],
            default_effort: "high".into(),
        };
        let listed = || vec![model("opencode-go/glm-5.3"), model("opencode/glm-5.3")];
        let plans = |plans: &[&str]| Some(plans.iter().map(|plan| plan.to_string()).collect::<Vec<_>>());
        let go = ("opencode-go/glm-5.3".to_string(), "low".to_string());
        assert_eq!(offered(listed(), &plans(&["go", "zen"]), &go.0, &go.1), Ok(go.clone()));
        // The Go account was disabled or signed out: its model is no longer kept, nor defaulted to.
        assert!(offered(listed(), &plans(&["zen"]), &go.0, &go.1).is_err());
        assert_eq!(first(paid(listed(), &plans(&["zen"]))).0, "opencode/glm-5.3");
        // Nor a model that left the list, or an effort it does not take.
        assert!(offered(listed(), &plans(&["go"]), "opencode-go/gone", "").is_err());
        assert!(offered(listed(), &plans(&["go"]), &go.0, "max").is_err());
        // Before any list was read, the shape is all there is to check.
        assert_eq!(offered(vec![], &plans(&["zen"]), &go.0, &go.1), Ok(go));
    }

    #[test]
    fn claude_runs_its_aliases_and_any_exact_model_id() {
        assert_eq!(
            default_engine("claude", &None),
            ("opus".to_string(), "medium".to_string())
        );
        // Choices saved when the list named exact models keep working, as exact models.
        for model in ["claude-opus-5-5", "claude-haiku-5-5", "claude-opus-5-6"] {
            assert_eq!(
                resolve("claude", model, "high", &None).unwrap(),
                (model.to_string(), "high".to_string())
            );
            assert_eq!(resolve_offline("claude", model, "").unwrap().1, "medium");
        }
        for model in ["bad model", "../x", "-p", "--model", ".hidden", "Opus", "a/b", ""] {
            assert!(resolve("claude", model, "", &None).is_err(), "{model}");
        }
        // The picker lists an exact id beside the aliases once it is the choice.
        let listed = with_choice("claude", models("claude", &None), "claude-opus-5-6");
        assert_eq!(listed.len(), 4);
        assert_eq!(listed[3].label, "Opus 5.6");
        assert_eq!(with_choice("claude", models("claude", &None), "opus").len(), 3);
        assert_eq!(with_choice("codex", vec![], "gpt-5.5").len(), 0);
    }

    #[test]
    fn claude_labels_read_the_family_and_version() {
        assert_eq!(claude_label("opus"), "Opus (latest)");
        assert_eq!(claude_label("claude-opus-5-6"), "Opus 5.6");
        assert_eq!(claude_label("claude-sonnet-4-20250514"), "Sonnet 4");
        assert_eq!(claude_label("claude-opus-4-1-20250805"), "Opus 4.1");
        assert_eq!(claude_label("claude-fable-5-2"), "Fable 5.2");
        assert_eq!(claude_label("claude-opus"), "claude-opus");
        assert_eq!(claude_label("claude-opus-5-6-preview"), "claude-opus-5-6-preview");
        assert_eq!(claude_label("opusplan"), "opusplan");
    }

    #[test]
    fn labels_name_the_provider_model_and_effort() {
        assert_eq!(label("claude", "claude-opus-5-5", "high"), "Claude · Opus 5.5 · high");
        assert_eq!(label("claude", "opus", "high"), "Claude · Opus (latest) · high");
        assert_eq!(
            label("opencode", "opencode-go/glm-5.3", "high"),
            "OpenCode · opencode-go/glm-5.3 · high"
        );
    }
}
