//! Conectar, desconectar e dizer como está cada destino. Tudo recebe os
//! caminhos e o cofre por fora, para os testes usarem pastas temporárias.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::git::{self, GitState};
use super::keys::{self, Vault};
use super::settings_file::{self, Settings};
use super::types::{ConnectPreview, IntegrationStatus, IntegrationTarget, Target, TargetStatus};
use crate::fsutil::write_atomic;

const CANNOT_READ: &str = "Não consegui ler o arquivo de configuração do Claude.";
const CANNOT_WRITE: &str = "Não consegui gravar o arquivo de configuração do Claude.";
const CANNOT_BACKUP: &str = "Não consegui guardar a cópia de segurança. Nada foi alterado.";
const CANNOT_REGISTER: &str = "Não consegui guardar a lista de conexões do focusbrew.";
const FOLDER_NOT_FOUND: &str = "Pasta não encontrada.";
/// O que fica na cópia de segurança no lugar da chave do hook.
const REMOVED_KEY: &str = "chave-removida-pelo-focusbrew";

pub struct Env<'a> {
    /// A pasta do Claude Code do usuário (normalmente `~/.claude`).
    pub claude_dir: PathBuf,
    /// Onde o focusbrew anota o que conectou.
    pub registry: PathBuf,
    pub backups: PathBuf,
    pub hook_url: String,
    pub vault: &'a dyn Vault,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Connection {
    pub target: Target,
    pub label: Option<String>,
    /// O arquivo não existia: ao desconectar, pode sair de novo.
    pub created_file: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Registry {
    pub targets: Vec<Connection>,
}

/// Sem arquivo = nada conectado. Um arquivo estragado fica onde está e para
/// tudo: tratá-lo como vazio apagaria as chaves e deixaria hooks esquecidos.
pub fn load_registry(path: &Path) -> Result<Registry, String> {
    let broken = || {
        format!(
            "A lista de conexões do focusbrew está estragada ou não pode ser lida. Nada foi alterado. \
             Corrija o arquivo, ou apague-o e conecte de novo cada pasta antes de desconectar alguma: {}",
            path.display()
        )
    };
    match fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|_| broken()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Registry::default()),
        Err(_) => Err(broken()),
    }
}

fn save_registry(path: &Path, registry: &Registry) -> Result<(), String> {
    let raw = serde_json::to_vec_pretty(registry).map_err(|_| CANNOT_REGISTER.to_string())?;
    write_atomic(path, &raw).map_err(|_| CANNOT_REGISTER.to_string())
}

fn comparable(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn same_target(a: &Target, b: &Target) -> bool {
    match (a, b) {
        (Target::ClaudeUser, Target::ClaudeUser) => true,
        (Target::Folder { path: a }, Target::Folder { path: b }) => comparable(a) == comparable(b),
        _ => false,
    }
}

fn last_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).find(|p| !p.is_empty()).unwrap_or(path)
}

/// O nome que a pessoa deu à pasta que contém `cwd`; sem isso, o nome da pasta.
pub fn session_name(registry: &Registry, cwd: &str) -> String {
    let inside = comparable(cwd);
    registry
        .targets
        .iter()
        .filter_map(|c| match (&c.target, &c.label) {
            (Target::Folder { path }, Some(label)) => Some((comparable(path), label)),
            _ => None,
        })
        .filter(|(path, _)| {
            inside.strip_prefix(path.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        .max_by_key(|(path, _)| path.len())
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| last_name(cwd).to_string())
}

/// Caminho completo e sem barra sobrando, para o mesmo destino não entrar duas vezes.
fn normalize(target: &Target) -> Result<Target, String> {
    match target {
        Target::ClaudeUser => Ok(Target::ClaudeUser),
        Target::Folder { path } => {
            let path = Path::new(path.trim());
            if !path.is_absolute() {
                return Err(FOLDER_NOT_FOUND.to_string());
            }
            let full = std::path::absolute(path).map_err(|_| FOLDER_NOT_FOUND.to_string())?;
            let text = full.to_str().ok_or(FOLDER_NOT_FOUND)?;
            let trimmed = text.trim_end_matches(['/', '\\']);
            // `C:` sozinho significa outra coisa: a raiz fica com a barra.
            let path = if trimmed.is_empty() || trimmed.ends_with(':') { text } else { trimmed };
            Ok(Target::Folder { path: path.to_string() })
        }
    }
}

fn settings_path(env: &Env, target: &Target) -> PathBuf {
    match target {
        Target::ClaudeUser => env.claude_dir.join("settings.json"),
        Target::Folder { path } => Path::new(path).join(".claude").join("settings.local.json"),
    }
}

/// Se o arquivo é um atalho (symlink), grava no destino dele em vez de trocar o atalho.
fn follow_link(file: &Path) -> PathBuf {
    let mut path = file.to_path_buf();
    for _ in 0..8 {
        let Ok(next) = fs::read_link(&path) else { break };
        path = match path.parent() {
            Some(parent) => parent.join(next),
            None => next,
        };
    }
    path
}

fn read_optional(file: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(file) {
        Ok(raw) => Ok(Some(raw)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(CANNOT_READ.to_string()),
    }
}

struct Current {
    target: Target,
    file: PathBuf,
    real: PathBuf,
    raw: Option<Vec<u8>>,
    settings: Settings,
}

fn open(env: &Env, target: &Target) -> Result<Current, String> {
    let target = normalize(target)?;
    let file = settings_path(env, &target);
    let real = follow_link(&file);
    let raw = read_optional(&real)?;
    let settings = settings_file::parse(raw.as_deref().unwrap_or_default())?;
    Ok(Current { target, file, real, raw, settings })
}

fn require_folder(target: &Target) -> Result<(), String> {
    match target {
        Target::Folder { path } if !Path::new(path).is_dir() => Err(FOLDER_NOT_FOUND.to_string()),
        _ => Ok(()),
    }
}

/// O nome depende só do conteúdo: a mesma cópia nunca é sobrescrita por outra.
fn backup_path(env: &Env, target: &Target, raw: &[u8]) -> PathBuf {
    let slug: String = match target {
        Target::ClaudeUser => "claude-usuario".to_string(),
        Target::Folder { path } => last_name(path)
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .take(40)
            .collect(),
    };
    let hash: String = Sha256::digest(raw).iter().take(8).map(|b| format!("{b:02x}")).collect();
    env.backups.join(format!("{slug}-{hash}.json"))
}

/// A cópia de segurança nunca guarda a chave do hook: só ela é trocada, o resto
/// do arquivo fica byte a byte.
fn without_keys(env: &Env, raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut secrets = settings_file::our_keys(&settings_file::parse(raw)?);
    secrets.extend(env.vault.get(keys::HOOK_KEY)?);
    let mut text = String::from_utf8(raw.to_vec()).map_err(|_| CANNOT_BACKUP.to_string())?;
    // Um valor curto não é uma chave nossa, e trocá-lo estragaria o resto.
    for secret in secrets.iter().filter(|s| s.len() >= 16) {
        text = text.replace(secret.as_str(), REMOVED_KEY);
    }
    Ok(text.into_bytes())
}

fn backup(env: &Env, target: &Target, raw: &[u8]) -> Result<(), String> {
    let copy = without_keys(env, raw)?;
    let path = backup_path(env, target, &copy);
    if path.exists() {
        return Ok(());
    }
    write_atomic(&path, &copy).map_err(|_| CANNOT_BACKUP.to_string())
}

pub fn preview(env: &Env, target: &Target) -> Result<ConnectPreview, String> {
    let mut current = open(env, target)?;
    require_folder(&current.target)?;
    load_registry(&env.registry)?;
    let backup_file = match current.raw.as_deref() {
        Some(raw) => Some(backup_path(env, &current.target, &without_keys(env, raw)?).display().to_string()),
        None => None,
    };
    let mut warnings = Vec::new();
    if current.settings.get("disableAllHooks").and_then(|v| v.as_bool()) == Some(true) {
        warnings.push("Os hooks estão desligados neste arquivo (disableAllHooks): o Claude não vai avisar o focusbrew.".to_string());
    }
    if current.settings.contains_key("allowedHttpHookUrls") {
        warnings.push(format!(
            "Este arquivo limita os endereços de hooks (allowedHttpHookUrls): inclua {} na lista.",
            env.hook_url
        ));
    }
    settings_file::add_hooks(&mut current.settings, &env.hook_url, "preview")?;
    if git::inspect(&current.real)? == GitState::NotIgnored {
        warnings.push("Esta pasta usa Git: o focusbrew vai pedir ao Git (info/exclude) para deixar este arquivo fora dos commits.".to_string());
    }
    if current.target == Target::ClaudeUser {
        warnings.push("Vale para as sessões do Claude Code deste usuário. Agentes do OpenBot não leem este arquivo: conecte a pasta de cada um.".to_string());
    }
    Ok(ConnectPreview {
        file: current.file.display().to_string(),
        creates_file: current.raw.is_none(),
        events: settings_file::EVENTS.iter().map(|e| e.to_string()).collect(),
        backup_file,
        warnings,
    })
}

/// Também serve para consertar um destino que perdeu os hooks.
pub fn connect(env: &Env, target: &Target, label: Option<String>) -> Result<(), String> {
    let mut current = open(env, target)?;
    require_folder(&current.target)?;
    // Falha cedo, antes de tocar no cofre ou no Git.
    settings_file::add_hooks(&mut current.settings, &env.hook_url, "preview")?;
    let before = load_registry(&env.registry)?;
    git::protect(&current.real)?;
    if current.real != current.file {
        git::protect(&current.file)?;
    }

    let undo = |error: String| {
        let _ = save_registry(&env.registry, &before);
        if before.targets.is_empty() {
            let _ = keys::remove(env.vault);
        }
        error
    };
    let key = keys::ensure(env.vault).map_err(&undo)?;
    settings_file::add_hooks(&mut current.settings, &env.hook_url, &key).map_err(&undo)?;
    if let Some(raw) = &current.raw {
        backup(env, &current.target, raw).map_err(&undo)?;
    }

    let mut after = before.clone();
    let previous = after.targets.iter().position(|c| same_target(&c.target, &current.target));
    let connection = Connection {
        target: current.target.clone(),
        label: label.map(|l| l.trim().to_string()).filter(|l| !l.is_empty()),
        created_file: current.raw.is_none() || previous.is_some_and(|i| after.targets[i].created_file),
    };
    match previous {
        Some(i) => after.targets[i] = connection,
        None => after.targets.push(connection),
    }
    // Anota antes de gravar: nunca há hook nosso que o focusbrew desconheça.
    save_registry(&env.registry, &after).map_err(&undo)?;
    write_atomic(&current.real, &settings_file::render(&current.settings))
        .map_err(|_| undo(CANNOT_WRITE.to_string()))
}

/// Tira só os hooks do focusbrew. Sem nenhum destino, apaga as duas chaves.
pub fn disconnect(env: &Env, target: &Target) -> Result<(), String> {
    let mut current = open(env, target)?;
    let mut registry = load_registry(&env.registry)?;
    let found = registry.targets.iter().position(|c| same_target(&c.target, &current.target));

    if let Some(raw) = &current.raw {
        if settings_file::remove_hooks(&mut current.settings) {
            backup(env, &current.target, raw)?;
            let created_by_us = found.is_some_and(|i| registry.targets[i].created_file);
            if current.settings.is_empty() && created_by_us {
                fs::remove_file(&current.real).map_err(|_| CANNOT_WRITE.to_string())?;
                // Só sai se ficou vazia.
                if matches!(current.target, Target::Folder { .. }) {
                    if let Some(dir) = current.real.parent() {
                        let _ = fs::remove_dir(dir);
                    }
                }
            } else {
                write_atomic(&current.real, &settings_file::render(&current.settings))
                    .map_err(|_| CANNOT_WRITE.to_string())?;
            }
        }
    }

    if let Some(i) = found {
        registry.targets.remove(i);
        save_registry(&env.registry, &registry)?;
    }
    if registry.targets.is_empty() {
        keys::remove(env.vault)?;
    }
    Ok(())
}

/// O `~/.claude` vem sempre primeiro, conectado ou não.
pub fn status(env: &Env) -> Result<IntegrationStatus, String> {
    let registry = load_registry(&env.registry)?;
    let present = |name| env.vault.get(name).ok().flatten();
    let hook_key = present(keys::HOOK_KEY).filter(|_| present(keys::APP_KEY).is_some());
    let check = |target: &Target| {
        let ok = open(env, target).ok().is_some_and(|c| {
            hook_key.as_deref().is_some_and(|k| settings_file::is_connected(&c.settings, &env.hook_url, k))
        });
        if ok { TargetStatus::Connected } else { TargetStatus::NeedsRepair }
    };

    let user = registry.targets.iter().find(|c| c.target == Target::ClaudeUser);
    let mut targets = vec![IntegrationTarget {
        target: Target::ClaudeUser,
        label: user.and_then(|c| c.label.clone()),
        status: user.map_or(TargetStatus::Disconnected, |c| check(&c.target)),
    }];
    targets.extend(registry.targets.iter().filter(|c| c.target != Target::ClaudeUser).map(|c| {
        IntegrationTarget { target: c.target.clone(), label: c.label.clone(), status: check(&c.target) }
    }));
    Ok(IntegrationStatus { targets })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_integration::git::tests::{repo, sh, temp_dir};
    use crate::ai_integration::keys::tests::MemoryVault;
    use serde_json::{json, Value};

    const URL: &str = "http://127.0.0.1:8765/api/ai/hook";

    struct Sandbox {
        root: PathBuf,
        vault: MemoryVault,
    }

    impl Sandbox {
        fn new() -> Self {
            let root = temp_dir();
            fs::create_dir_all(root.join("project")).unwrap();
            Sandbox { root, vault: MemoryVault::default() }
        }

        fn env(&self) -> Env<'_> {
            Env {
                claude_dir: self.root.join("claude"),
                registry: self.root.join("data").join("ai_targets.json"),
                backups: self.root.join("data").join("ai-backups"),
                hook_url: URL.to_string(),
                vault: &self.vault,
            }
        }

        fn folder(&self) -> Target {
            Target::Folder { path: self.root.join("project").to_str().unwrap().to_string() }
        }

        fn file(&self) -> PathBuf {
            self.root.join("project").join(".claude").join("settings.local.json")
        }

        fn put(&self, text: &str) {
            fs::create_dir_all(self.file().parent().unwrap()).unwrap();
            fs::write(self.file(), text).unwrap();
        }

        fn json(&self) -> Value {
            serde_json::from_slice(&fs::read(self.file()).unwrap()).unwrap()
        }

        fn keys(&self) -> usize {
            self.vault.0.lock().unwrap().len()
        }

        fn statuses(&self) -> Vec<TargetStatus> {
            status(&self.env()).unwrap().targets.iter().map(|t| t.status).collect()
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_missing_file_is_created_and_removed_again() {
        let s = Sandbox::new();
        let p = preview(&s.env(), &s.folder()).unwrap();
        assert!(p.creates_file);
        assert_eq!(p.backup_file, None);
        assert_eq!(p.events.len(), 10);
        // a prévia não grava nada
        assert!(!s.file().exists());
        assert!(!s.env().registry.exists());
        assert_eq!(s.keys(), 0);

        connect(&s.env(), &s.folder(), Some("  thomas  ".into())).unwrap();
        assert_eq!(s.keys(), 2);
        assert_eq!(s.statuses(), [TargetStatus::Disconnected, TargetStatus::Connected]);
        assert_eq!(status(&s.env()).unwrap().targets[1].label.as_deref(), Some("thomas"));
        let hook = &s.json()["hooks"]["Stop"][0]["hooks"][0];
        let key = s.vault.get(keys::HOOK_KEY).unwrap().unwrap();
        assert_eq!(hook["headers"]["Authorization"], format!("Bearer {key}"));
        let app = s.vault.get(keys::APP_KEY).unwrap().unwrap();
        assert!(!fs::read_to_string(s.file()).unwrap().contains(&app), "a chave do app não sai do cofre");
        assert!(!fs::read_to_string(s.env().registry).unwrap().contains(&key));

        disconnect(&s.env(), &s.folder()).unwrap();
        assert!(!s.file().exists());
        assert!(!s.file().parent().unwrap().exists());
        assert_eq!(s.keys(), 0);
        assert_eq!(s.statuses(), [TargetStatus::Disconnected]);
    }

    #[test]
    fn an_empty_file_stays_as_a_file() {
        let s = Sandbox::new();
        s.put("");
        connect(&s.env(), &s.folder(), None).unwrap();
        disconnect(&s.env(), &s.folder()).unwrap();
        assert_eq!(s.json(), json!({}));
    }

    #[test]
    fn third_party_content_survives_and_is_backed_up_first() {
        let s = Sandbox::new();
        let original = r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"say"}]}]}}"#;
        s.put(original);
        let p = preview(&s.env(), &s.folder()).unwrap();
        connect(&s.env(), &s.folder(), None).unwrap();
        connect(&s.env(), &s.folder(), None).unwrap(); // não duplica
        assert_eq!(s.json()["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(s.json()["model"], "opus");
        assert_eq!(fs::read_to_string(p.backup_file.unwrap()).unwrap(), original);
        assert_eq!(status(&s.env()).unwrap().targets.len(), 2);

        disconnect(&s.env(), &s.folder()).unwrap();
        assert_eq!(s.json(), serde_json::from_str::<Value>(original).unwrap());
    }

    #[test]
    fn an_invalid_file_is_never_written() {
        let s = Sandbox::new();
        s.put("{ not json");
        for result in [
            preview(&s.env(), &s.folder()).map(|_| ()),
            connect(&s.env(), &s.folder(), None),
            disconnect(&s.env(), &s.folder()),
        ] {
            assert_eq!(result.unwrap_err(), settings_file::INVALID_FILE);
        }
        assert_eq!(fs::read_to_string(s.file()).unwrap(), "{ not json");
        assert_eq!(s.keys(), 0);
    }

    #[test]
    fn the_user_file_is_a_target_too_and_keys_live_while_there_is_a_target() {
        let s = Sandbox::new();
        connect(&s.env(), &Target::ClaudeUser, None).unwrap();
        connect(&s.env(), &s.folder(), None).unwrap();
        assert!(s.root.join("claude").join("settings.json").exists());
        disconnect(&s.env(), &Target::ClaudeUser).unwrap();
        assert_eq!(s.keys(), 2, "ainda há uma pasta conectada");
        disconnect(&s.env(), &s.folder()).unwrap();
        assert_eq!(s.keys(), 0);
    }

    #[test]
    fn altered_hooks_or_a_lost_key_ask_for_repair_and_connecting_repairs() {
        let s = Sandbox::new();
        connect(&s.env(), &s.folder(), None).unwrap();
        let mut altered = s.json();
        altered["hooks"].as_object_mut().unwrap().remove("Interrupt");
        s.put(&altered.to_string());
        assert_eq!(s.statuses()[1], TargetStatus::NeedsRepair);
        connect(&s.env(), &s.folder(), None).unwrap();
        assert_eq!(s.statuses()[1], TargetStatus::Connected);
        s.vault.delete(keys::HOOK_KEY).unwrap();
        assert_eq!(s.statuses()[1], TargetStatus::NeedsRepair);
    }

    #[test]
    fn a_deleted_folder_can_still_be_disconnected() {
        let s = Sandbox::new();
        connect(&s.env(), &s.folder(), None).unwrap();
        fs::remove_dir_all(s.root.join("project")).unwrap();
        assert_eq!(s.statuses()[1], TargetStatus::NeedsRepair);
        disconnect(&s.env(), &s.folder()).unwrap();
        assert_eq!(s.statuses().len(), 1);
        assert_eq!(connect(&s.env(), &s.folder(), None).unwrap_err(), FOLDER_NOT_FOUND);
    }

    #[test]
    fn a_tracked_file_is_refused_without_writing_the_key() {
        let s = Sandbox::new();
        let dir = repo();
        let file = dir.join(".claude").join("settings.local.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{}").unwrap();
        sh(&dir, &["add", "-f", ".claude/settings.local.json"]);
        let target = Target::Folder { path: dir.to_str().unwrap().to_string() };
        assert!(preview(&s.env(), &target).is_err());
        assert!(connect(&s.env(), &target, None).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{}");
        assert_eq!(s.keys(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    // A chave nunca vai para a cópia de segurança; o resto do arquivo fica byte a byte.
    #[test]
    fn backups_never_hold_the_hook_key() {
        let s = Sandbox::new();
        s.put(r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"say"}]}]}}"#);
        connect(&s.env(), &s.folder(), None).unwrap();
        let key = s.vault.get(keys::HOOK_KEY).unwrap().unwrap();
        let connected = fs::read_to_string(s.file()).unwrap();

        // reconectar, depois de a chave do cofre se perder: a antiga também não sai
        s.vault.delete(keys::HOOK_KEY).unwrap();
        let copy = preview(&s.env(), &s.folder()).unwrap().backup_file.unwrap();
        connect(&s.env(), &s.folder(), None).unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), connected.replace(&key, "chave-removida-pelo-focusbrew"));
        let new_key = s.vault.get(keys::HOOK_KEY).unwrap().unwrap();
        assert_ne!(new_key, key);

        disconnect(&s.env(), &s.folder()).unwrap();
        let copies: Vec<String> = fs::read_dir(s.env().backups)
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        // sem a chave, o arquivo antes e depois de reconectar é o mesmo: uma cópia só
        assert_eq!(copies.len(), 2);
        assert!(copies.iter().all(|c| !c.contains(&key) && !c.contains(&new_key)));
    }

    // Uma lista estragada não pode virar "nada conectado": isso apagaria as chaves.
    #[test]
    fn a_broken_connection_list_stops_everything_and_is_left_alone() {
        let s = Sandbox::new();
        connect(&s.env(), &Target::ClaudeUser, None).unwrap();
        connect(&s.env(), &s.folder(), None).unwrap();
        let hooks = fs::read(s.file()).unwrap();
        fs::write(s.env().registry, "{ broken").unwrap();
        fs::create_dir_all(s.root.join("other")).unwrap();
        let other = Target::Folder { path: s.root.join("other").to_str().unwrap().to_string() };

        assert!(preview(&s.env(), &other).is_err());
        assert!(connect(&s.env(), &other, None).is_err());
        assert!(disconnect(&s.env(), &s.folder()).is_err());
        assert!(status(&s.env()).is_err());
        assert_eq!(s.keys(), 2);
        assert_eq!(fs::read(s.file()).unwrap(), hooks);
        assert!(!s.root.join("other").join(".claude").exists());
        assert_eq!(fs::read_to_string(s.env().registry).unwrap(), "{ broken");
    }

    #[test]
    fn errors_never_carry_a_key() {
        let s = Sandbox::new();
        connect(&s.env(), &s.folder(), None).unwrap();
        let key = s.vault.get(keys::HOOK_KEY).unwrap().unwrap();
        // um arquivo com a chave, mas estragado
        s.put(&format!("{{\"hooks\": \"Bearer {key}\""));
        let errors = [
            connect(&s.env(), &s.folder(), None).unwrap_err(),
            disconnect(&s.env(), &s.folder()).unwrap_err(),
            preview(&s.env(), &s.folder()).unwrap_err(),
        ];
        assert!(errors.iter().all(|e| !e.contains(&key)));
        assert!(!serde_json::to_string(&status(&s.env()).unwrap()).unwrap().contains(&key));
    }

    #[test]
    fn a_failed_write_leaves_no_trace() {
        let s = Sandbox::new();
        // `.claude` é um arquivo: não dá para criar o settings dentro.
        fs::write(s.root.join("project").join(".claude"), "x").unwrap();
        assert!(connect(&s.env(), &s.folder(), None).is_err());
        assert_eq!(s.statuses(), [TargetStatus::Disconnected]);
        assert_eq!(s.keys(), 0);
    }

    #[test]
    fn sessions_are_named_after_the_connected_folder() {
        let registry = Registry {
            targets: vec![
                Connection { target: Target::Folder { path: r"C:\Agents\thomas".into() }, label: Some("thomas".into()), created_file: true },
                Connection { target: Target::Folder { path: r"C:\Agents\thomas\site".into() }, label: Some("site".into()), created_file: true },
                Connection { target: Target::Folder { path: r"C:\Agents\haynna".into() }, label: None, created_file: true },
            ],
        };
        assert_eq!(session_name(&registry, r"c:\agents\Thomas\app"), "thomas");
        assert_eq!(session_name(&registry, "C:/Agents/thomas/site/src"), "site");
        assert_eq!(session_name(&registry, r"C:\Agents\thomas-2"), "thomas-2");
        assert_eq!(session_name(&registry, r"C:\Agents\haynna\"), "haynna");
    }
}
