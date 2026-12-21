# Contrato da API: Estado da IA no Widget - Fase 1a

**Data:** 2026-12-17 · **Versão:** 1.0 · **Fase:** 1a (rotas, chaves, estados)

---

## 1. Autenticação

### Duas chaves diferentes

| Chave | Escopo | Acesso | Armazenamento |
|---|---|---|---|
| **Hook Key** | Cria eventos | `POST /api/ai/hook` apenas | Arquivo de configuração do Claude (`.claude/settings.json` ou projeto) |
| **App Key** | Lê estado e relatório | `GET /api/ai/state`, `GET /api/ai/report?from&to` | Cofre de credenciais do Windows (`%APPDATA%\Microsoft\Vault\`, via Windows Credential Manager) |

### Validação

- **Sem autenticação:** `401 Unauthorized`
- **Chave errada:** `401 Unauthorized`
- **Chave do hook na rota de app:** `401 Unauthorized` (mesmo que válida)
- **Host inválido:** `400 Bad Request` (checagem atual mantida)
- **Corpo > 32 MB:** `413 Payload Too Large` (recusado sem travar Claude)

---

## 2. Rotas

### 2.1 `POST /api/ai/hook` (Hook Key)

**Autenticação:** Bearer token no header `Authorization`

**Timeout:** 2 s (máximo)

**Eventos tratados:**
- `UserPromptSubmit`
- `PostToolUse`
- `PostToolUseFailure`
- `PermissionRequest`
- `Stop`
- `StopFailure`
- `SessionEnd`
- `Notification`
- `PostToolBatch`
- `Interrupt`

#### Entrada

```json
{
  "hook_event_name": "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" | "PermissionRequest" | "Stop" | "StopFailure" | "SessionEnd" | "Notification" | "PostToolBatch" | "Interrupt",
  "session_id": "string (UUID ou similar)",
  "cwd": "string (caminho do projeto ou workspace)",
  "transcript_path": "string (caminho do arquivo de transcript, não gravado)",
  "prompt_id": "string (identificador único da mensagem)",
  "permission_mode": "default" | "approve_on_success" | ...,
  
  // Campos específicos por evento (nunca gravados no log)
  "prompt": "string (apenas em UserPromptSubmit, não gravado)",
  "tool_name": "string (nome da ferramenta em PermissionRequest, PostToolUse, etc)",
  "tool_input": "object (entrada da ferramenta em PermissionRequest, PostToolUse, não gravado)",
  "permission_suggestions": "object[] (sugestões em PermissionRequest)",
  "last_assistant_message": "string (apenas em Stop, não gravado)",
  "stop_hook_active": "boolean",
  "background_tasks": "object[] (em Stop: tarefas em segundo plano ainda vivas; só o id é lido, não gravado)",
  "agent_id": "string (só nos eventos de um subagente; guardado só em memória)",
  "session_crons": "object",
  "effort": "string",
  "model": "string",
  "context_window": "number",
  "reason": "string (motivo em SessionEnd)",
  "notification_type": "string (em Notification; só `permission_prompt` importa)",
  "tool_calls": "object[] (em PostToolBatch: tool_name e tool_input, não gravados)"
}
```

#### Resposta (todos os eventos)

**Status:** `200 OK` em até 2 s

**Corpo:** Vazio (sem JSON)

Todos os eventos recebem resposta vazia NA HORA, sem atrasos. A folga de 1 s vale só para calcular o estado `waiting_you` na leitura, não para a resposta HTTP.

#### Efeitos no banco

- **UserPromptSubmit:** cria/atualiza sessão com estado `"working"`, marca hora de início
- **PostToolUse:** mantém estado `"working"`, registra nome da ferramenta
- **PostToolUseFailure:** mantém estado `"working"`, registra erro (tipo, não mensagem)
- **PermissionRequest:** cria pedido com ID gerado pelo serviço e registra a ferramenta. O pedido só aparece (e o estado vira `"waiting_you"`, depois de 1 s) quando há diálogo na tela: na hora para `AskUserQuestion`, `ExitPlanMode` e os cartões do OpenBot (lista abaixo); para as demais, quando chega o `Notification` `permission_prompt` (cerca de 6 s). O Claude envia `PermissionRequest` também para chamadas que o app anfitrião libera sozinho
- **PostToolBatch:** limpa os pedidos das chamadas do lote (cobre a negação com instrução)
- **Interrupt:** a pessoa apertou Esc ou negou no diálogo; estado vira `"stopped"` e os pedidos são limpos
- **Stop:** estado vira `"done"`, marca fim. Limpa os pedidos do agente principal; ver "Subagentes"
- **StopFailure:** estado vira `"error"`, marca fim. Mesma regra de limpeza do `Stop`
- **SessionEnd:** estado vira `"stopped"` (parada final), limpa pedidos pendentes
- **Notification:** `permission_prompt` torna visível o pedido mais antigo ainda oculto. Com pergunta aberta, o primeiro aviso é o dela; um segundo aviso mostra também a permissão que espera (ver "Passagem do aviso"). Os outros tipos são só registrados

#### Regras de privacidade

Nunca gravar nem logar em texto:
- `prompt`
- `tool_input`
- `last_assistant_message`
- `transcript_path` (ignorar completamente)

Gravar apenas:
- `session_id`
- `cwd` (pasta do projeto)
- `tool_name` (nome, não entrada)
- `hook_event_name` (tipo de evento)
- Horários (início, fim, intervalos de trabalho)
- Estados
- `error_type` apenas se vier um campo de tipo no payload (nunca mensagem)

---

### 2.2 `GET /api/ai/state` (App Key)

**Autenticação:** Bearer token no header `Authorization`

**Query strings:** nenhum parâmetro obrigatório

#### Resposta

```json
{
  "sessions": [
    {
      "session_id": "string (UUID)",
      "cwd": "string (pasta do projeto)",
      "state": "working" | "waiting_you" | "done" | "error" | "stopped" | "no_signal",
      "started_at": "ISO 8601 timestamp",
      "ended_at": "ISO 8601 timestamp (null se ainda rodando)",
      "ai_elapsed_ms": number (tempo de trabalho, não espera),
      "pending_requests": [
        {
          "request_id": "string (gerado pelo serviço)",
          "tool_name": "string",
          "created_at": "ISO 8601 timestamp",
          "pending_ms": number,
          "question": "boolean (a pessoa está sendo perguntada, não só pedindo permissão)"
        }
      ],
      "last_tool": "string (nome da última ferramenta, null se nenhuma)"
    }
  ],
  "timestamp": "ISO 8601 timestamp (hora do servidor)"
}
```

#### Estados

| Estado | Quando entra | Quando sai |
|---|---|---|
| `working` | `UserPromptSubmit`, `PostToolUse`, pedido respondido | `Stop`, `StopFailure`, pedido visível há mais de 1 s |
| `waiting_you` | Pedido visível há mais de 1 s | `PostToolUse` correspondente, `PostToolUseFailure` correspondente, novo `UserPromptSubmit`, `Stop`, `SessionEnd`; a sessão sai da lista após 24 h sem evento |
| `done` | `Stop` | 10 min depois → `stopped`; sem evento > 30 min → `no_signal` |
| `error` | `StopFailure` | 10 min depois → `stopped` |
| `stopped` | 10 min após `done` ou `error`, `SessionEnd` ou `Interrupt` | (final, limpeza por retenção) |
| `no_signal` | Sessão `working` sem evento > 30 min | Novo evento volta para `working`; tempo após último evento NÃO conta |

#### Limpeza de pedido

Um `PermissionRequest` é limpo quando:
1. `PostToolUse` correspondente chega (hash de `tool_name` + `tool_input` em memória)
2. `PostToolUseFailure` correspondente chega
3. Novo `UserPromptSubmit` na mesma sessão (só pedidos do agente principal)
4. `Stop` ou `StopFailure` (pedidos do agente principal e de subagentes que saíram de `background_tasks`)
5. `SessionEnd`
6. `Interrupt`
7. `PostToolBatch` que traz a chamada

Em `AskUserQuestion`, `ExitPlanMode` e nos cartões do OpenBot o `PostToolUse` é casado só pelo nome, porque a resposta pode mudar o `tool_input`.

**Subagentes:** um subagente em segundo plano continua depois do `Stop` do principal, com o diálogo na tela. O serviço distingue quem pediu pelo `agent_id`:

- cada agente só fecha, por `PostToolUse`, `PostToolUseFailure` e `PostToolBatch`, os próprios pedidos;
- `UserPromptSubmit` não fecha pedido de subagente: o Claude envia esse evento sozinho quando um subagente termina, mesmo com o diálogo de outro aberto;
- `Stop` e `StopFailure` fecham o pedido de subagente só quando o `id` dele já não está em `background_tasks`. É o que cobre o subagente parado sem resposta, que não envia `SubagentStop`. Sem a lista no evento, o pedido fica;
- `SessionEnd` e `Interrupt` fecham tudo.

Uma lista `background_tasks` com algum item sem `id` em texto vale como lista ausente: ninguém é fechado por ela. Lista vazia quer dizer que ninguém está vivo. `agent_id` que não é texto continua identificando um subagente, e `tool_calls` que não é lista é ignorado, sem recusar o evento.

**Passagem do aviso:** o `Notification` não diz de qual chamada é o diálogo. Quando o pedido visível de uma permissão é fechado, por qualquer evento, o aviso passa para o pedido oculto mais antigo que já existia quando ele apareceu pela primeira vez. Quem recebe o aviso guarda a hora dele (`confirmed_at`), então a cadeia nunca alcança chamadas nascidas depois. Quando vários pedidos visíveis fecham juntos, o aviso mais antigo escolhe primeiro. Cada pergunta aberta consome um aviso; um aviso a mais mostra a permissão mais antiga ainda oculta.

Limites, por falta de um sinal que diga qual chamada está na tela:

- o aviso passado adiante pode cair num comando liberado sozinho que ainda está rodando. Quando ele termina, o aviso pode ir para outro que também já existia no primeiro aviso, e só some quando não sobra nenhum;
- quando vários pedidos visíveis fecham juntos, cada aviso passa para um oculto, então vários comandos podem aparecer de uma vez;
- com pergunta aberta, um segundo `Notification` repetido é contado como o de uma permissão e pode mostrar um comando liberado sozinho;
- a espera é contada de `created_at` a `cleaned_at`: um comando liberado sozinho que recebe o aviso entra inteiro como espera (menos o primeiro segundo) e sai do tempo da IA;
- se o Claude não mandar o aviso da própria pergunta (pessoa digitando, por exemplo), o aviso seguinte é contado como o dela e a permissão que espera atrás não aparece. O mesmo vale para um cartão do OpenBot sem aviso próprio;
- depois de o serviço reiniciar, não se sabe se a pergunta já consumiu o aviso dela: todo aviso conta como dela.

Depois de o serviço reiniciar, a origem se perde: um pedido de subagente aberto antes é tratado como do agente principal no `Stop` e no `UserPromptSubmit`.

**Cartões do OpenBot:** param o agente até a pessoa responder. Valem na hora e saem com `question: true`. Lista exata, todos conferidos na descrição da ferramenta:

- `mcp__openbot__acknowledge_request`, `mcp__openbot__ask_ui`, `mcp__openbot__ask_user`
- `mcp__openbot__request_api_key`, `mcp__openbot__request_location`, `mcp__openbot__send_gmail_draft`
- `mcp__openbot_browser__request_link_payment`, `mcp__openbot_browser__request_takeover`, `mcp__openbot_browser__request_vault_item`

Os mesmos cartões podem chegar por `mcp__openbot__tool_call`. O serviço lê só o campo `name` da entrada (`openbot.ask_ui` ou `mcp__openbot__ask_ui`) e grava o pedido com o nome do cartão. Nada mais da entrada é guardado. Um `tool_call` comum não avisa nem limpa um cartão.

Ficaram fora, porque só esperam a pessoa às vezes: `submit_secret` (só sem `loginId`), `fill_card` (primeiro uso no site), `request_near_payment` (salvo regra do dono), `send_feedback`, `suggest_marketplace_app` e `user_computer`.

Sessões sem nenhum evento há mais de 24 h saem da resposta de `/state`, em qualquer estado, mesmo com pedido aberto: é o caso da sessão que morre sem `SessionEnd`. Um evento novo a traz de volta. A limpeza por retenção apaga do banco e também da memória.

**Nota:** o hash é guardado em memória durante a sessão, nunca no banco, para evitar limpeza errada quando a mesma ferramenta roda duas vezes.

**Tempo esperando você:** contado separadamente em `ai_waiting_ms` (não inclui este tempo em `ai_elapsed_ms`).

#### Sessões simultâneas

- Por projeto (mesmo `cwd`): soma tudo
- No total do dia: mostra tempo de relógio (não tempo corrido de CPU)
- Exemplo: 2 sessões juntas por 1 h = 1 h no dia, 1 h em cada projeto

---

### 2.3 `GET /api/ai/report?from={from}&to={to}` (App Key)

**Autenticação:** Bearer token no header `Authorization`

**Query strings:**
- `from`: ISO 8601 timestamp (obrigatório)
- `to`: ISO 8601 timestamp (obrigatório)

#### Resposta

```json
{
  "period": {
    "from": "ISO 8601 timestamp",
    "to": "ISO 8601 timestamp"
  },
  "summary": {
    "ai_time_ms": number (tempo de trabalho da IA),
    "sessions_count": number,
    "errors_count": number
  },
  "by_project": [
    {
      "cwd": "string (pasta do projeto)",
      "ai_time_ms": number,
      "sessions": number,
      "errors": number
    }
  ],
  "by_tool": [
    {
      "tool_name": "string",
      "calls": number,
      "ai_time_ms": number (tempo enquanto esta ferramenta era a última ativa)
    }
  ],
  "sessions": [
    {
      "session_id": "string",
      "cwd": "string",
      "started_at": "ISO 8601",
      "ended_at": "ISO 8601",
      "ai_elapsed_ms": number,
      "ai_waiting_ms": number (tempo em waiting_you),
      "state": "done" | "error" | "stopped"
    }
  ]
}
```

---

## 3. Banco de dados (`ai_sessions`)

### Schema

```sql
CREATE TABLE ai_sessions (
  session_id TEXT PRIMARY KEY,
  cwd TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'working',
  started_at TIMESTAMP NOT NULL,
  ended_at TIMESTAMP,
  last_event_at TIMESTAMP NOT NULL,
  created_at TIMESTAMP NOT NULL,
  updated_at TIMESTAMP NOT NULL
);

CREATE TABLE ai_work_spans (
  span_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
  start_at TIMESTAMP NOT NULL,
  end_at TIMESTAMP,
  created_at TIMESTAMP NOT NULL,
  FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
);

CREATE TABLE ai_requests (
  request_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
  tool_name TEXT NOT NULL,
  created_at TIMESTAMP NOT NULL,
  cleaned_at TIMESTAMP,
  FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
);

CREATE TABLE ai_events (
  event_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
  hook_event_name TEXT NOT NULL,
  tool_name TEXT,
  error_type TEXT,
  created_at TIMESTAMP NOT NULL,
  FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
);

CREATE INDEX idx_ai_sessions_cwd ON ai_sessions(cwd);
CREATE INDEX idx_ai_sessions_created_at ON ai_sessions(created_at);
CREATE INDEX idx_ai_work_spans_session ON ai_work_spans(session_id);
CREATE INDEX idx_ai_requests_session ON ai_requests(session_id);
CREATE INDEX idx_ai_events_session ON ai_events(session_id);
```

**Cálculo de tempo para relatório:**
- `ai_elapsed_ms`: SOMA dos intervalos de `ai_work_spans` onde `state` foi `working` (derivado em leitura, não armazenado)
- `ai_waiting_ms`: SOMA dos intervalos em `waiting_you` (também derivado)
- Por período: cortar `ai_work_spans.start_at` e `ai_work_spans.end_at` pela faixa `from`/`to`
- Tempo de relógio do dia (§4.4): UNIÃO dos intervalos de todas as sessões (não SOMA)

### Retenção

- Mesma da tabela `activities` (já configurada no focusbrew)
- Usar o mesmo job de limpeza

### Migração reversível

```rust
// up: criar tabelas
// down: dropar tabelas
```

---

## 4. Chaves

### Hook Key

**Geração:**
- Aleatória, 32 bytes hex (ou similar)
- Primeira vez: gerar automaticamente quando usuário ativa a integração em Configurações
- Armazenamento: arquivo de configuração do Claude (`.claude/settings.json` ou projeto)

**Exemplo no settings.json:**
```json
{
  "hooks": {
    "UserPromptSubmit": [{
      "hooks": [{
        "type": "http",
        "url": "http://127.0.0.1:8765/api/ai/hook",
        "timeout": 30,
        "headers": {
          "Authorization": "Bearer $FOCUSBREW_HOOK_KEY"
        },
        "allowedEnvVars": ["FOCUSBREW_HOOK_KEY"]
      }]
    }]
  },
  "env": {
    "FOCUSBREW_HOOK_KEY": "<valor aleatório>"
  }
}
```

**Nota:** `allowedEnvVars` é obrigatório; sem ele, a variável não é expandida.

### App Key

**Geração:**
- Aleatória, 32 bytes hex (ou similar)
- Primeira vez: criar quando usuário ativa "Conectar Claude Code" em Configurações
- Armazenamento: Cofre de credenciais do Windows (Windows Credential Manager)
- Escopo: `Focusbrew AI - App Key` (ou similar)

**Leitura no Rust:**
```rust
// Use crate com backend Windows Credential Manager (pesquisar qual é atual/recomendada)
// Se credencial não existir: gerar nova, gravar no cofre, usar
// Se cofre falhar: retornar erro 500 nas rotas de app (integração desligada)
// Sem fallback em arquivo de texto
```

---

## 5. Validações de Segurança

| Validação | Código | Comportamento |
|---|---|---|
| Sem `Authorization` header | `401 Unauthorized` | Rejeitar, não bloquear Claude |
| Token inválido | `401 Unauthorized` | Rejeitar, não bloquear Claude |
| Hook key em rota de app | `401 Unauthorized` | Rejeitar |
| App key em POST /api/ai/hook | `401 Unauthorized` | Rejeitar |
| Host ≠ 127.0.0.1 | `400 Bad Request` | Rejeitar (checagem atual) |
| Corpo > 32 MB | `413 Payload Too Large` | Rejeitar, não bloquear Claude |
| JSON inválido | `400 Bad Request` | Rejeitar, não gravar, não bloquear Claude |
| Falta `session_id` | `400 Bad Request` | Rejeitar, não gravar, não bloquear Claude |

**Tempo máximo:** nenhum erro deve levar > 2 s

---

## 6. Integração desligada por padrão

- Sem ativação em Configurações → Claude não envia hooks
- Widget não consulta a API
- Relatório não mostra nada

---

## 7. Exemplo de Fluxo

```
1. Claude Code inicia sessão (session_id: abc123)
   POST /api/ai/hook
   {
     "hook_event_name": "UserPromptSubmit",
     "session_id": "abc123",
     "cwd": "/projetos/meu-app",
     ...
   }
   ← 200 OK { "status": "ok" }
   → DB: ai_sessions(state='working', started_at=now)

2. Widget consulta estado
   GET /api/ai/state
   ← 200 OK {
     "sessions": [{
       "session_id": "abc123",
       "state": "working",
       "started_at": "2026-12-17T14:30:00Z",
       ...
     }]
   }

3. Claude pede permissão
   POST /api/ai/hook
   {
     "hook_event_name": "PermissionRequest",
     "session_id": "abc123",
     "tool_name": "Bash",
     ...
   }
   ← 200 OK { "status": "ok" } (na hora, em < 1 s)
   → DB: ai_requests(request_id=gen(), tool_name='Bash')
   → 1 s depois: ai_sessions(state='waiting_you')

4. Widget mostra pedido
   GET /api/ai/state
   ← {
     "sessions": [{
       "state": "waiting_you",
       "pending_requests": [{
         "request_id": "req123",
         "tool_name": "Bash",
         "pending_ms": 1200
       }]
     }]
   }

5. Claude termina
   POST /api/ai/hook
   {
     "hook_event_name": "Stop",
     "session_id": "abc123",
     ...
   }
   ← 200 OK
   → DB: ai_sessions(state='done', ended_at=now)

6. 10 min depois, estado vira "stopped"
   (cleanup automático)

7. Relatório do dia
   GET /api/ai/report?from=2026-12-17T00:00:00Z&to=2026-12-17T23:59:59Z
   ← {
     "summary": {
       "ai_time_ms": 15000,
       "sessions_count": 3,
       ...
     }
   }
```

---

## 8. Critérios de Aceite (Fase 1a)

- ✓ **S1:** Mudança de estado aparece em `/api/ai/state` em até 2 s
- ✓ **S3:** Com serviço parado, integração desligada ou chave errada, Claude segue normal
- ✓ Testes de máquina de estados (folga de 1 s, limpeza de pedido, "sem sinal")
- ✓ Testes de segurança (401, chave do hook vs app, Host, corpo > 32 MB)
- ✓ `cargo test` e `clippy` passam
- ✓ Rotas existentes continuam iguais
- ✓ Migração reversível
- ✓ Nenhum comando, prompt ou resposta no log

---

## 9. Próximas fases

- **1b (Pedro):** Indicador, avisos, Configurações, relatório (ui)
- **2 (Thomas + Pedro):** Permitir e negar (decisions)
- **3 (Thomas + Pedro):** Responder perguntas com texto livre
