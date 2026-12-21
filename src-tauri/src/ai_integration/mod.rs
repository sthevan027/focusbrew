//! Estado da IA (Fase 1b): conecta o Claude Code ao serviço local, lê o que as
//! sessões estão fazendo e avisa quando alguma precisa da pessoa.

mod client;
pub mod commands;
mod connect;
mod git;
mod keys;
mod monitor;
mod overview;
mod settings_file;
pub mod types;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

pub use monitor::spawn as spawn_monitor;

/// Há pelo menos um destino conectado (o serviço local precisa estar rodando).
pub fn is_connected() -> bool {
    !monitor::registry().targets.is_empty()
}

#[derive(Default)]
pub struct AiShared {
    /// O front já soube que a integração está ligada: ao desligar, é preciso avisar.
    pub(crate) announced_enabled: AtomicBool,
    /// Um conectar/desconectar por vez.
    pub(crate) changing: Mutex<()>,
}

/// `CLAUDE_CONFIG_DIR` quando definido, senão `~/.claude`.
fn claude_dir() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().join(".claude")))
}

fn env(vault: &dyn keys::Vault) -> Result<connect::Env<'_>, String> {
    let missing = "Não encontrei as pastas do usuário.";
    // Pasta local, não a que acompanha o perfil entre máquinas: os caminhos são desta.
    let data = crate::config::try_local_data_dir().ok_or(missing)?;
    Ok(connect::Env {
        claude_dir: claude_dir().ok_or(missing)?,
        registry: data.join("ai_targets.json"),
        backups: data.join("ai-backups"),
        hook_url: settings_file::hook_url(crate::commands::ACTIVITY_PORT),
        vault,
    })
}
