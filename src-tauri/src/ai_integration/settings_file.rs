//! Mexe só nos hooks do focusbrew dentro de um arquivo de configuração do
//! Claude Code; todo o resto do arquivo passa adiante como estava.

use serde_json::{json, Map, Value};

/// Eventos que o serviço entende (ver `verificacao-eventos.md` da Fase 1b:
/// sem `PostToolBatch` e `Interrupt` um pedido negado fica preso).
pub const EVENTS: [&str; 10] = [
    "UserPromptSubmit",
    "PermissionRequest",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "Stop",
    "StopFailure",
    "SessionEnd",
    "Interrupt",
];

const HOOK_PATH: &str = "api/ai/hook";
/// Segundos. Curto para o Claude não ficar esperando um serviço travado.
const HOOK_TIMEOUT_SECS: u32 = 2;

pub const INVALID_FILE: &str =
    "O arquivo de configuração do Claude não é um JSON válido. Nada foi alterado; corrija o arquivo e tente de novo.";
const UNEXPECTED_SHAPE: &str =
    "A parte \"hooks\" do arquivo de configuração do Claude está em um formato inesperado. Nada foi alterado.";

pub type Settings = Map<String, Value>;

pub fn hook_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/{HOOK_PATH}")
}

/// Arquivo vazio vale `{}`. Qualquer outra coisa que não seja um objeto é recusada.
pub fn parse(raw: &[u8]) -> Result<Settings, String> {
    let raw = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Ok(Settings::new());
    }
    match serde_json::from_slice::<Value>(raw) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(INVALID_FILE.to_string()),
    }
}

pub fn render(settings: &Settings) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(settings).expect("a JSON map always serializes");
    out.push(b'\n');
    out
}

/// Um hook nosso: HTTP, nesta máquina, na rota do focusbrew.
fn is_ours(hook: &Value) -> bool {
    if hook.get("type").and_then(Value::as_str) != Some("http") {
        return false;
    }
    let Some(rest) = hook.get("url").and_then(Value::as_str).and_then(|u| u.strip_prefix("http://"))
    else {
        return false;
    };
    let Some((authority, path)) = rest.split_once('/') else {
        return false;
    };
    let host = authority.split(':').next().unwrap_or_default();
    matches!(host, "127.0.0.1" | "localhost") && path.trim_end_matches('/') == HOOK_PATH
}

fn group_hooks(group: &Value) -> impl Iterator<Item = &Value> {
    group.get("hooks").and_then(Value::as_array).into_iter().flatten()
}

fn event_groups<'a>(settings: &'a Settings, event: &str) -> impl Iterator<Item = &'a Value> {
    settings
        .get("hooks")
        .and_then(|h| h.get(event))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// As chaves que os hooks do focusbrew levam no arquivo, em qualquer evento.
pub fn our_keys(settings: &Settings) -> Vec<String> {
    let events = settings.get("hooks").and_then(Value::as_object);
    events
        .into_iter()
        .flat_map(|events| events.values())
        .filter_map(Value::as_array)
        .flatten()
        .flat_map(group_hooks)
        .filter(|hook| is_ours(hook))
        .filter_map(|hook| hook.pointer("/headers/Authorization").and_then(Value::as_str))
        .filter_map(|value| value.strip_prefix("Bearer "))
        .map(str::to_string)
        .collect()
}

/// Tira os hooks do focusbrew. Só apaga um grupo, evento ou a chave `hooks`
/// quando ficou vazio por causa da remoção.
pub fn remove_hooks(settings: &mut Settings) -> bool {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return false;
    };
    let mut removed = false;
    let mut emptied_events = Vec::new();
    for (event, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else { continue };
        let mut removed_here = false;
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = list.len();
            list.retain(|hook| !is_ours(hook));
            if list.len() == before {
                return true;
            }
            removed_here = true;
            !list.is_empty()
        });
        removed |= removed_here;
        if removed_here && groups.is_empty() {
            emptied_events.push(event.clone());
        }
    }
    for event in &emptied_events {
        hooks.shift_remove(event);
    }
    if removed && hooks.is_empty() {
        settings.shift_remove("hooks");
    }
    removed
}

/// Põe (ou repõe) um hook do focusbrew em cada evento. Chamar duas vezes dá o
/// mesmo resultado que chamar uma.
pub fn add_hooks(settings: &mut Settings, url: &str, key: &str) -> Result<(), String> {
    if let Some(hooks) = settings.get("hooks") {
        let hooks = hooks.as_object().ok_or(UNEXPECTED_SHAPE)?;
        if EVENTS.iter().any(|e| hooks.get(*e).is_some_and(|v| !v.is_array())) {
            return Err(UNEXPECTED_SHAPE.to_string());
        }
    }
    remove_hooks(settings);
    let hooks = settings
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or(UNEXPECTED_SHAPE)?;
    for event in EVENTS {
        hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or(UNEXPECTED_SHAPE)?
            .push(json!({
                "matcher": "*",
                "hooks": [{
                    "type": "http",
                    "url": url,
                    "headers": { "Authorization": format!("Bearer {key}") },
                    "timeout": HOOK_TIMEOUT_SECS,
                }],
            }));
    }
    Ok(())
}

/// Todos os eventos têm o hook com o endereço e a chave atuais.
pub fn is_connected(settings: &Settings, url: &str, key: &str) -> bool {
    let authorization = format!("Bearer {key}");
    EVENTS.iter().all(|event| {
        event_groups(settings, event).flat_map(group_hooks).any(|hook| {
            is_ours(hook)
                && hook.get("url").and_then(Value::as_str) == Some(url)
                && hook.pointer("/headers/Authorization").and_then(Value::as_str) == Some(&authorization)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:8765/api/ai/hook";

    fn settings(raw: &str) -> Settings {
        parse(raw.as_bytes()).unwrap()
    }

    #[test]
    fn connecting_adds_one_hook_per_event_and_twice_does_not_duplicate() {
        let mut s = Settings::new();
        add_hooks(&mut s, URL, "k").unwrap();
        let once = s.clone();
        add_hooks(&mut s, URL, "k").unwrap();
        assert_eq!(s, once);
        for event in EVENTS {
            assert_eq!(event_groups(&s, event).count(), 1, "{event}");
        }
        assert!(is_connected(&s, URL, "k"));
        assert!(!is_connected(&s, URL, "another key"));
        assert!(!is_connected(&s, "http://127.0.0.1:9/api/ai/hook", "k"));
    }

    // Os hooks de terceiros, no mesmo evento e até no mesmo grupo, ficam.
    #[test]
    fn third_party_hooks_and_other_keys_survive_connect_and_disconnect() {
        let original = settings(
            r#"{
              "model": "opus",
              "permissions": { "allow": ["Read"] },
              "hooks": {
                "Stop": [ { "hooks": [ { "type": "command", "command": "say done" } ] } ],
                "PreToolUse": [ { "matcher": "Bash", "hooks": [ { "type": "command", "command": "lint" } ] } ],
                "SessionStart": [],
                "Notification": [ { "matcher": "*", "hooks": [
                    { "type": "http", "url": "http://127.0.0.1:9999/other" },
                    { "type": "http", "url": "https://example.com/api/ai/hook" }
                ] } ]
              },
              "env": { "A": "1" }
            }"#,
        );
        let mut s = original.clone();
        add_hooks(&mut s, URL, "k").unwrap();
        assert_eq!(event_groups(&s, "Stop").count(), 2);
        assert_eq!(s["model"], "opus");
        assert!(remove_hooks(&mut s));
        assert_eq!(s, original);
        // a ordem das chaves também é a original
        assert_eq!(render(&s), render(&original));
    }

    #[test]
    fn removing_from_a_shared_group_keeps_the_neighbour() {
        let mut s = settings(
            r#"{"hooks":{"Stop":[{"matcher":"*","hooks":[
                {"type":"command","command":"mine"},
                {"type":"http","url":"http://localhost:1234/api/ai/hook"}
            ]}]}}"#,
        );
        assert!(remove_hooks(&mut s));
        assert_eq!(s["hooks"]["Stop"][0]["hooks"], json!([{"type":"command","command":"mine"}]));
    }

    #[test]
    fn disconnecting_leaves_an_empty_object_when_only_our_hooks_were_there() {
        let mut s = Settings::new();
        add_hooks(&mut s, URL, "k").unwrap();
        assert!(remove_hooks(&mut s));
        assert!(s.is_empty());
        assert!(!remove_hooks(&mut s));
    }

    #[test]
    fn empty_and_bom_files_are_read_and_broken_ones_are_refused() {
        assert!(parse(b"").unwrap().is_empty());
        assert!(parse(b" \r\n ").unwrap().is_empty());
        assert_eq!(parse(b"\xEF\xBB\xBF{\"a\":1}").unwrap()["a"], 1);
        for bad in ["{", "[1]", "null", "{\"a\":1,}", "// comment\n{}"] {
            assert_eq!(parse(bad.as_bytes()).unwrap_err(), INVALID_FILE, "{bad}");
        }
    }

    #[test]
    fn an_unexpected_hooks_shape_is_refused_and_left_alone() {
        for bad in [r#"{"hooks":[]}"#, r#"{"hooks":"x"}"#, r#"{"hooks":{"Stop":{}}}"#] {
            let mut s = settings(bad);
            let before = s.clone();
            assert!(add_hooks(&mut s, URL, "k").is_err(), "{bad}");
            assert_eq!(s, before, "{bad}");
        }
    }
}
