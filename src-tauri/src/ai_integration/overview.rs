//! Transforma a resposta do serviço no `AiOverview` e decide quando avisar.

use std::collections::HashSet;

use serde_json::Value;

use super::client::RawState;
use super::connect::{session_name, Registry};
use super::types::{AiOverview, AiPending, AiSession, AiState, PendingKind, ServiceStatus};

/// Um pedido mais novo que isto ainda pode se resolver sozinho.
const PENDING_AFTER_MS: u64 = 1000;

pub fn build(registry: &Registry, fetched: Result<RawState, ServiceStatus>, now: String) -> AiOverview {
    let (service, raw) = match fetched {
        Ok(state) => (ServiceStatus::Online, state.sessions),
        Err(status) => (status, Vec::new()),
    };
    let mut sessions = Vec::new();
    let mut pending = Vec::new();
    for session in raw {
        let Ok(state) = serde_json::from_value::<AiState>(Value::String(session.state)) else { continue };
        if state == AiState::Stopped {
            continue;
        }
        let name = session_name(registry, &session.cwd);
        for request in session.pending_requests {
            if request.pending_ms < PENDING_AFTER_MS {
                continue;
            }
            pending.push(AiPending {
                kind: if request.question { PendingKind::Question } else { PendingKind::Permission },
                request_id: request.request_id,
                session_id: session.session_id.clone(),
                name: name.clone(),
                tool_name: request.tool_name,
                created_at: request.created_at,
            });
        }
        sessions.push(AiSession {
            session_id: session.session_id,
            name,
            cwd: session.cwd,
            state,
            started_at: session.started_at,
            ended_at: session.ended_at,
            ai_elapsed_ms: session.ai_elapsed_ms,
            last_tool: session.last_tool,
        });
    }
    sessions.sort_by(|a, b| (&a.started_at, &a.session_id).cmp(&(&b.started_at, &b.session_id)));
    pending.sort_by(|a, b| (&a.created_at, &a.request_id).cmp(&(&b.created_at, &b.request_id)));
    let most_urgent = [AiState::WaitingYou, AiState::Error, AiState::Working, AiState::Done]
        .into_iter()
        .find(|state| sessions.iter().any(|s| s.state == *state));
    AiOverview {
        enabled: !registry.targets.is_empty(),
        service,
        most_urgent,
        sessions,
        pending,
        updated_at: now,
    }
}

/// O que justifica um evento novo: tudo menos o relógio (o front conta o tempo).
pub fn comparable(overview: &AiOverview) -> AiOverview {
    let mut copy = overview.clone();
    copy.updated_at.clear();
    copy.sessions.iter_mut().for_each(|s| s.ai_elapsed_ms = 0);
    copy
}

#[derive(Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// Lembra o que já existia, para avisar uma vez só e nunca do que é antigo.
#[derive(Default)]
pub struct Notifier {
    started: bool,
    requests: HashSet<String>,
    finishes: HashSet<(String, String)>,
}

impl Notifier {
    pub fn observe(&mut self, overview: &AiOverview, needs_you: bool, done: bool) -> Vec<Notice> {
        if !overview.enabled {
            *self = Notifier::default();
            return Vec::new();
        }
        // Serviço fora do ar não apaga a memória: senão tudo seria avisado de novo.
        if overview.service != ServiceStatus::Online {
            return Vec::new();
        }
        let mut notices = Vec::new();
        for p in &overview.pending {
            if self.requests.insert(p.request_id.clone()) && self.started && needs_you {
                notices.push(Notice {
                    title: format!("{} precisa de você", p.name),
                    body: match p.kind {
                        PendingKind::Question => "Fez uma pergunta.",
                        PendingKind::Permission => "Pediu permissão.",
                    }
                    .to_string(),
                });
            }
        }
        for s in &overview.sessions {
            let (title, body) = match s.state {
                AiState::Done => ("terminou", "O Claude acabou a tarefa."),
                AiState::Error => ("parou com erro", "Veja na janela do Claude."),
                _ => continue,
            };
            let finish = (s.session_id.clone(), s.ended_at.clone().unwrap_or_default());
            if self.finishes.insert(finish) && self.started && done {
                notices.push(Notice { title: format!("{} {title}", s.name), body: body.to_string() });
            }
        }
        self.started = true;
        notices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_integration::client::{RawRequest, RawSession};
    use crate::ai_integration::connect::Connection;
    use crate::ai_integration::types::Target;

    fn registry() -> Registry {
        Registry {
            targets: vec![Connection {
                target: Target::Folder { path: r"C:\a\thomas".into() },
                label: Some("thomas".into()),
                created_file: true,
            }],
        }
    }

    fn request(id: &str, tool: &str, pending_ms: u64) -> RawRequest {
        let question = tool == "AskUserQuestion";
        RawRequest { request_id: id.into(), tool_name: tool.into(), created_at: id.into(), pending_ms, question }
    }

    fn session(id: &str, state: &str, requests: Vec<RawRequest>) -> RawSession {
        RawSession {
            session_id: id.into(),
            cwd: r"C:\a\thomas".into(),
            state: state.into(),
            started_at: id.into(),
            ended_at: (state == "done" || state == "error").then(|| "end".to_string()),
            ai_elapsed_ms: 10,
            pending_requests: requests,
            last_tool: None,
        }
    }

    fn overview(sessions: Vec<RawSession>) -> AiOverview {
        build(&registry(), Ok(RawState { sessions }), "now".into())
    }

    #[test]
    fn stopped_sessions_leave_and_pending_is_oldest_first_after_one_second() {
        let o = overview(vec![
            session("1", "waiting_you", vec![request("c", "AskUserQuestion", 1500), request("d", "Bash", 999)]),
            session("2", "waiting_you", vec![request("b", "Bash", 1000)]),
            session("3", "stopped", vec![]),
            session("4", "something new", vec![]),
        ]);
        assert_eq!(o.sessions.len(), 2);
        assert_eq!(o.pending.iter().map(|p| p.request_id.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(o.pending[0].kind, PendingKind::Permission);
        assert_eq!(o.pending[1].kind, PendingKind::Question);
        assert_eq!(o.pending[1].name, "thomas");
        assert!(o.enabled);
    }

    #[test]
    fn the_most_urgent_state_wins() {
        for (states, expected) in [
            (vec!["done", "working", "error", "waiting_you"], Some(AiState::WaitingYou)),
            (vec!["done", "working", "error"], Some(AiState::Error)),
            (vec!["done", "working"], Some(AiState::Working)),
            (vec!["no_signal", "done"], Some(AiState::Done)),
            (vec!["no_signal"], None),
        ] {
            let o = overview(states.iter().enumerate().map(|(i, s)| session(&i.to_string(), s, vec![])).collect());
            assert_eq!(o.most_urgent, expected, "{states:?}");
        }
    }

    #[test]
    fn the_clock_alone_is_not_a_change() {
        let a = overview(vec![session("1", "working", vec![])]);
        let mut b = a.clone();
        b.updated_at = "later".into();
        b.sessions[0].ai_elapsed_ms = 999;
        assert_eq!(comparable(&a), comparable(&b));
        b.sessions[0].state = AiState::Done;
        assert_ne!(comparable(&a), comparable(&b));
    }

    #[test]
    fn a_denied_request_disappears() {
        let waiting = overview(vec![session("1", "waiting_you", vec![request("r", "Bash", 7000)])]);
        assert_eq!(waiting.pending.len(), 1);
        let denied = overview(vec![session("1", "stopped", vec![])]);
        assert!(denied.pending.is_empty() && denied.sessions.is_empty());
        assert_eq!(denied.most_urgent, None);
    }

    #[test]
    fn one_notice_per_request_and_per_finish_and_none_for_what_was_already_there() {
        let mut n = Notifier::default();
        let old = overview(vec![
            session("1", "waiting_you", vec![request("old", "Bash", 9000)]),
            session("2", "done", vec![]),
        ]);
        assert_eq!(n.observe(&old, true, true), []);
        let new = overview(vec![
            session("1", "waiting_you", vec![request("old", "Bash", 9000), request("new", "AskUserQuestion", 2000)]),
            session("2", "done", vec![]),
            session("3", "error", vec![]),
        ]);
        let notices = n.observe(&new, true, true);
        assert_eq!(notices.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), ["thomas precisa de você", "thomas parou com erro"]);
        assert_eq!(n.observe(&new, true, true), []);
        // o serviço cai e volta: nada é repetido
        let offline = build(&registry(), Err(ServiceStatus::Offline), "now".into());
        assert_eq!(n.observe(&offline, true, true), []);
        assert_eq!(n.observe(&new, true, true), []);
    }

    #[test]
    fn each_notice_can_be_turned_off_and_is_not_sent_later() {
        let mut n = Notifier::default();
        n.observe(&overview(vec![]), false, false);
        let new = overview(vec![
            session("1", "waiting_you", vec![request("r", "Bash", 9000)]),
            session("2", "done", vec![]),
        ]);
        assert_eq!(n.observe(&new, false, false), []);
        assert_eq!(n.observe(&new, true, true), []);
    }

    #[test]
    fn notices_carry_only_the_name_and_the_kind() {
        let mut n = Notifier::default();
        n.observe(&overview(vec![]), true, true);
        let notices = n.observe(&overview(vec![session("1", "waiting_you", vec![request("r", "Bash", 9000)])]), true, true);
        assert_eq!(notices, [Notice { title: "thomas precisa de você".into(), body: "Pediu permissão.".into() }]);
    }
}
