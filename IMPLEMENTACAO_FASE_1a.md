# Implementação: AI State Service - Fase 1a

**Branch:** `feat/ai-state-service`
**Base:** dev (0.8.1-beta.1)

## Plano de Implementação

### 1. Estrutura de arquivos

```
src-tauri-service/
├── src/
│   ├── ai/
│   │   ├── mod.rs           (mod, re-exports)
│   │   ├── models.rs        (structs: AiSession, AiEvent, etc)
│   │   ├── auth.rs          (validação de chaves)
│   │   ├── service.rs       (lógica de negócio)
│   │   └── handlers.rs      (rotas POST /api/ai/hook, GET /api/ai/state, GET /api/ai/report)
│   ├── migrations/
│   │   └── 001_create_ai_tables.sql
│   ├── api.rs               (adicionar ai handlers ao router)
│   ├── storage.rs           (adicionar métodos para ai_*)
│   └── ...existing
├── tests/
│   ├── test_ai_auth.rs      (testes de autenticação)
│   ├── test_ai_state_machine.rs (testes de máquina de estados)
│   ├── test_ai_routes.rs    (testes de rotas)
│   └── test_ai_security.rs  (testes de segurança)
└── docs/
    └── superpowers/
        └── specs/
            └── 2026-12-15-estado-da-ia-design.md (spec completa)
```

### 2. Passos de implementação

#### 2.1 Modelos e tipos (ai/models.rs)
- [x] Planejar
- [ ] `AiSession` (session_id, cwd, state, started_at, ended_at, last_event_at)
- [ ] `AiWorkSpan` (session_id, start_at, end_at)
- [ ] `AiRequest` (request_id, session_id, tool_name, created_at, cleaned_at)
- [ ] `AiEvent` (event_id, session_id, hook_event_name, tool_name, error_type, created_at)
- [ ] Enum `AiState` (working, waiting_you, done, error, stopped, no_signal)
- [ ] Enums de eventos

#### 2.2 Autenticação (ai/auth.rs)
- [ ] Validação de Bearer token
- [ ] Leitura de hook key (do arquivo settings.json ou env)
- [ ] Leitura de app key (Windows Credential Manager)
- [ ] Geração de chaves (primeira vez)
- [ ] Separação de escopos (hook vs app)

#### 2.3 Banco de dados (storage.rs + migrations)
- [ ] Executar migração 001_create_ai_tables.sql
- [ ] Métodos para CRUD em ai_sessions
- [ ] Métodos para CRUD em ai_work_spans
- [ ] Métodos para CRUD em ai_requests
- [ ] Métodos para CRUD em ai_events

#### 2.4 Lógica de negócio (ai/service.rs)
- [ ] Processar eventos do hook
- [ ] Máquina de estados
- [ ] Limpeza de pedidos
- [ ] Cálculo de tempos de trabalho
- [ ] Derivação de relatório

#### 2.5 Rotas (ai/handlers.rs + api.rs)
- [ ] POST /api/ai/hook (hook key) - responder vazio em até 2s
- [ ] GET /api/ai/state (app key) - retornar estado atual
- [ ] GET /api/ai/report?from&to (app key) - retornar relatório
- [ ] Tratamento de erros (401, 400, 413)

#### 2.6 Testes (tests/)
- [ ] Autenticação (hook key vs app key, chave errada, sem chave)
- [ ] Máquina de estados (folga 1s, limpeza, no_signal)
- [ ] Tempo em intervalos (duas sessões juntas = 1h)
- [ ] Segurança (body > 1MB, JSON inválido, Host inválido)

### 3. Critérios de Aceite

- [x] Especificação incluída no PR
- [ ] S1: mudança de estado em até 2s
- [ ] S3: Claude segue normal sem serviço/integração/chave
- [ ] Testes de máquina de estados
- [ ] Testes de segurança
- [ ] cargo test + clippy passam
- [ ] Rotas existentes iguais
- [ ] Migração reversível
- [ ] Sem dados sensíveis no log

### 4. Status

**Iniciado:** 2026-12-17
**Fase:** 1a (rotas, chaves, estados)
**PR:** Em rascunho (link aqui depois de abrir)

