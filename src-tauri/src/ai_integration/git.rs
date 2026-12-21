//! O arquivo de configuração leva a chave do hook: se ele está dentro de um
//! repositório Git, garante que não vá parar em um commit.

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TRACKED: &str = "O Git já acompanha o arquivo de configuração do Claude nesta pasta, e a chave do focusbrew iria junto no próximo commit. Tire o arquivo do Git (git rm --cached) e tente de novo.";
const CANNOT_CHECK: &str =
    "Não consegui verificar no Git se o arquivo de configuração ficaria fora dos commits. Nada foi alterado.";

#[derive(Debug, PartialEq, Eq)]
pub enum GitState {
    /// Fora de qualquer repositório.
    NoRepository,
    /// Já ignorado pelo Git.
    Ignored,
    /// Precisa de uma linha em `info/exclude` antes de gravar.
    NotIgnored,
}

/// Pasta mais próxima do arquivo que já existe, e o caminho dali até ele.
fn split_existing(file: &Path) -> Option<(PathBuf, String)> {
    let dir = file.ancestors().skip(1).find(|a| a.is_dir())?;
    let relative = file.strip_prefix(dir).ok()?.to_str()?.replace('\\', "/");
    Some((dir.to_path_buf(), relative))
}

fn run(dir: &Path, args: &[&OsStr]) -> Result<(Option<i32>, String), String> {
    let mut command = Command::new("git");
    command
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command.output().map_err(|_| CANNOT_CHECK.to_string())?;
    Ok((output.status.code(), String::from_utf8_lossy(&output.stdout).trim_end().to_string()))
}

fn git(dir: &Path, args: &[&str]) -> Result<(Option<i32>, String), String> {
    run(dir, &args.iter().map(OsStr::new).collect::<Vec<_>>())
}

fn is_ignored(dir: &Path, relative: &str) -> Result<bool, String> {
    match git(dir, &["check-ignore", "-q", "--", relative])?.0 {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(CANNOT_CHECK.to_string()),
    }
}

/// Só lê. Recusa arquivo que o Git já acompanha.
pub fn inspect(file: &Path) -> Result<GitState, String> {
    let (dir, relative) = split_existing(file).ok_or(CANNOT_CHECK)?;
    if !dir.ancestors().any(|a| a.join(".git").exists()) {
        return Ok(GitState::NoRepository);
    }
    // `icase`: no Windows o mesmo arquivo pode estar no índice com outra caixa.
    let pathspec = format!(":(icase){relative}");
    match git(&dir, &["ls-files", "--error-unmatch", "--", &pathspec])?.0 {
        Some(0) => return Err(TRACKED.to_string()),
        Some(1) => {}
        _ => return Err(CANNOT_CHECK.to_string()),
    }
    Ok(if is_ignored(&dir, &relative)? { GitState::Ignored } else { GitState::NotIgnored })
}

fn escape_pattern(path: &str) -> String {
    path.chars()
        .flat_map(|c| {
            let escape = matches!(c, '*' | '?' | '[' | ']' | '\\');
            escape.then_some('\\').into_iter().chain([c])
        })
        .collect()
}

/// Deixa o arquivo fora dos commits (em `info/exclude`, que não é versionado).
/// Chamar antes de gravar a chave.
pub fn protect(file: &Path) -> Result<(), String> {
    if inspect(file)? != GitState::NotIgnored {
        return Ok(());
    }
    let (dir, relative) = split_existing(file).ok_or(CANNOT_CHECK)?;
    let (code, prefix) = git(&dir, &["rev-parse", "--show-prefix"])?;
    let (code_exclude, exclude) = git(&dir, &["rev-parse", "--git-path", "info/exclude"])?;
    if code != Some(0) || code_exclude != Some(0) || exclude.is_empty() {
        return Err(CANNOT_CHECK.to_string());
    }
    let exclude = dir.join(exclude);
    let line = format!("/{}", escape_pattern(&format!("{prefix}{relative}")));
    let append = || -> std::io::Result<()> {
        if let Some(parent) = exclude.parent() {
            fs::create_dir_all(parent)?;
        }
        let current = fs::read(&exclude).unwrap_or_default();
        let separator = if current.is_empty() || current.ends_with(b"\n") { "" } else { "\n" };
        let mut out = fs::OpenOptions::new().create(true).append(true).open(&exclude)?;
        writeln!(out, "{separator}{line}")
    };
    append().map_err(|_| CANNOT_CHECK.to_string())?;
    // Uma regra `!...` no .gitignore vence o exclude: confere de novo.
    if is_ignored(&dir, &relative)? {
        Ok(())
    } else {
        Err("O Git desta pasta força o arquivo de configuração do Claude a entrar nos commits (regra com \"!\" no .gitignore). Nada foi alterado.".to_string())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fb-ai-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn sh(dir: &Path, args: &[&str]) {
        let (code, _) = git(dir, args).unwrap();
        assert_eq!(code, Some(0), "git {args:?}");
    }

    pub(crate) fn repo() -> PathBuf {
        let dir = temp_dir();
        sh(&dir, &["init", "-q"]);
        sh(&dir, &["config", "user.email", "test@example.com"]);
        sh(&dir, &["config", "user.name", "test"]);
        sh(&dir, &["config", "core.excludesFile", "nenhum"]);
        dir
    }

    fn file_in(dir: &Path) -> PathBuf {
        dir.join(".claude").join("settings.local.json")
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn status(dir: &Path) -> String {
        git(dir, &["status", "--porcelain", "--untracked-files=all"]).unwrap().1
    }

    #[test]
    fn outside_a_repository_nothing_is_touched() {
        let dir = temp_dir();
        assert_eq!(inspect(&file_in(&dir)), Ok(GitState::NoRepository));
        assert_eq!(protect(&file_in(&dir)), Ok(()));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn inside_a_repository_the_file_stays_out_of_commits() {
        let dir = repo();
        // uma subpasta do repositório, com caracteres que o Git trataria como padrão
        let folder = dir.join("apps").join("web [v2]");
        fs::create_dir_all(&folder).unwrap();
        let file = file_in(&folder);
        assert_eq!(inspect(&file), Ok(GitState::NotIgnored));
        protect(&file).unwrap();
        protect(&file).unwrap(); // a segunda vez não repete a linha
        write(&file, "{}");
        assert_eq!(status(&dir), "");
        let exclude = fs::read_to_string(dir.join(".git/info/exclude")).unwrap();
        assert_eq!(exclude.matches("settings.local.json").count(), 1, "{exclude}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_worktree_where_git_is_a_file_is_protected_too() {
        let dir = repo();
        write(&dir.join("a.txt"), "a");
        sh(&dir, &["add", "a.txt"]);
        sh(&dir, &["commit", "-qm", "a"]);
        let tree = temp_dir().join("tree");
        sh(&dir, &["worktree", "add", "-q", "-b", "w", tree.to_str().unwrap()]);
        assert!(tree.join(".git").is_file());
        let file = file_in(&tree);
        protect(&file).unwrap();
        write(&file, "{}");
        assert_eq!(status(&tree), "");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(tree.parent().unwrap());
    }

    #[test]
    fn a_tracked_file_is_refused() {
        let dir = repo();
        let file = file_in(&dir);
        write(&file, "{}");
        sh(&dir, &["add", "-f", ".claude/settings.local.json"]);
        assert_eq!(inspect(&file).unwrap_err(), TRACKED);
        assert_eq!(protect(&file).unwrap_err(), TRACKED);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_gitignore_that_forces_the_file_in_is_refused() {
        let dir = repo();
        write(&dir.join(".gitignore"), "!.claude/settings.local.json\n");
        assert!(protect(&file_in(&dir)).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_repository_is_refused() {
        let dir = temp_dir();
        fs::write(dir.join(".git"), "gitdir: does-not-exist").unwrap();
        assert_eq!(protect(&file_in(&dir)).unwrap_err(), CANNOT_CHECK);
        let _ = fs::remove_dir_all(&dir);
    }
}
