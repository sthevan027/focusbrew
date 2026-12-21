# focusbrew: estado da IA, permissões e respostas pelo widget

**Data:** 2026-12-15 · **Estado:** rascunho para aprovação, sem código. Base: `dev` em 0.8.1-beta.1.

**Nota da Fase 1b:** a spec foi aprovada e a Fase 1 ficou sem responder pelo widget. Nos testes com o Claude Code real, uma permissão só pode ser mostrada quando o Claude avisa que há diálogo na tela (cerca de 6 s), e não após 1 s. O contrato atual do serviço está em [estado-da-ia-contrato-servico](2026-12-17-estado-da-ia-contrato-servico.md).

Legenda: **[Sthevan]** = decidido por ele. **[Eu]** = escolha do st.dev, pode trocar. **[Testado]** = teste prático em 15/12 com Claude Code 2.1.345. **[Doc]** = só documentação oficial. **[Código]** = lido no repositório.

## 1. Objetivo

Saber, sem trocar de janela, se a IA está parada, trabalhando, esperando você ou se terminou, e responder a ela pelo widget.

**Sucesso:**
- S1. O estado muda no widget em até 2 s depois do evento.
- S2. Dá para permitir, negar e responder pergunta de opções pelo widget, vendo projeto, ferramenta e comando completo.
- S3. Com focusbrew fechado, serviço parado ou integração desligada, o Claude funciona como hoje.
- S4. Nada é aprovado sem um clique seu.
- S5. O tempo da IA aparece no relatório separado do seu.

## 2. Escopo

**Entra [Sthevan]:** Claude Code e agentes do OpenBot que usam Claude; uso pessoal; receptor em Rust dentro de `src-tauri-service/`.

**Não entra na v1 [Eu]:** "permitir sempre"; aprovação automática; escrever uma mensagem nova para uma sessão parada (sem caminho documentado); relatório de equipe; outras IAs; Linux.

## 3. Resultado da Fase 0

| Pergunta | Resultado |
|---|---|
| Permitir pelo widget | **[Testado]** Sim. O comando rodou. |
| Negar pelo widget | **[Testado]** Sim. O comando não rodou e a IA recebeu o motivo. |
| Responder pergunta de opções | **[Testado]** Sim. A IA recebeu "Verde", escolhido pelo servidor de teste. |
| O pedido aparece também no app de origem enquanto o widget espera | **[Testado]** Sim, num app anfitrião simulado. Quem responde primeiro vale, e o outro pedido é cancelado. |
| focusbrew fechado | **[Testado]** O pedido continua no app de origem, sem aprovação automática. |
| Token errado ou ausente | **[Doc]** Erro não bloqueante, o fluxo normal segue. |
| Agentes do OpenBot leem os hooks globais (`~/.claude/settings.json`) | **Não.** As sessões abertas usam `--setting-sources=project,local`. |
| Hooks na pasta do projeto, com as mesmas opções do OpenBot | **[Testado]** Funcionam na simulação. **Não testado dentro do OpenBot.** |
| Token guardado no `env` do próprio arquivo de configuração | **[Testado]** Funciona. |

**Três descobertas que definem o desenho:**
1. **Pergunta vai por `PermissionRequest`, não por `PreToolUse`.** [Testado] Os dois respondem, mas com `PreToolUse` a pergunta não chega ao app de origem enquanto o widget segura a resposta.
2. **O Claude não avisa o widget quando você responde no outro lugar.** [Testado] A conexão ficou aberta depois da resposta. O widget precisa limpar o pedido pelos eventos seguintes.
3. **O pedido de permissão não traz identificador da chamada.** [Testado] O serviço gera o próprio id e relaciona por sessão + ferramenta + conteúdo.

**Falta verificar:** a janela de permissão no terminal interativo (testei modo não interativo e anfitrião simulado); um agente real do OpenBot; clique atrasado no widget depois da resposta no terminal.

## 4. Arquitetura

```
Claude Code ─┐  hook HTTP + token   ┌───────────────────┐  consulta 1 s  ┌────────┐
             ├─────────────────────►│ focusbrew-tracker │◄───────────────│ widget │
OpenBot ─────┘◄─────────────────────│  127.0.0.1:8765   │◄───────────────│        │
               permitir / negar /   └─────────┬─────────┘  decisão       └────────┘
               resposta                       ▼          (outra chave)
                                         activity.db
```

- **Presença [Eu]:** o serviço roda mesmo com o app fechado. Sem consulta do widget há mais de 5 s, ele responde vazio na hora e o pedido segue só no app de origem.
- **Espera [Eu]:** o hook de permissão espera até 10 min. Sem resposta, devolve vazio. Os eventos de estado são respondidos na hora, com limite de 2 s.
- O serviço nunca segura o banco ou o estado travado enquanto espera o clique.

### 4.1 Rotas novas

| Rota | Quem chama | Chave |
|---|---|---|
| `POST /api/ai/hook` | Claude | do hook |
| `GET /api/ai/state` | widget | do app |
| `POST /api/ai/requests/{id}/decision` | widget | do app |
| `GET /api/ai/report?from&to` | widget | do app |

### 4.2 Estados por sessão

| Estado | Entra quando |
|---|---|
| Trabalhando | `UserPromptSubmit`, `PostToolUse` ou pedido respondido |
| Esperando você | `PermissionRequest` pendente há mais de 1 s |
| Terminou | `Stop` |
| Com erro | `StopFailure` |
| Parada | 10 min depois de terminar, ou `SessionEnd` |

- **Por que 1 s [Eu]:** um app que aprova sozinho responde quase na hora. Sem essa folga o widget piscaria a cada comando.
- **Limpeza de pedido:** `PostToolUse` ou `PostToolUseFailure` correspondente, `Stop`, novo `UserPromptSubmit` ou `SessionEnd`.
- Sessão "trabalhando" sem evento há 30 min vira "sem sinal" e para de contar tempo.

### 4.3 Widget

- Indicador discreto com o estado mais urgente: esperando > erro > trabalhando > terminou.
- Abre sozinho quando há pedido, **sem roubar o foco do teclado** e sem botão pré-selecionado, para um Enter perdido não aprovar nada.
- Cartão: projeto (pasta), origem, ferramenta, **comando completo com rolagem** e os botões Negar, Permitir e "Responder no app".
- Vários pedidos viram fila, do mais antigo ao mais novo, com contador.
- Pergunta: opções, múltipla escolha quando for o caso e campo de texto livre.
- Aviso do Windows ao precisar de você e ao terminar, com opção de silenciar.

### 4.4 Tempo da IA

- Tabela nova `ai_sessions`; `activities` não muda. A mesma retenção vale para as duas.
- Conta só "trabalhando". O tempo esperando você fica separado.
- **Sessões simultâneas [Eu]:** por projeto, soma tudo; no total do dia, mostra o tempo de relógio. Duas IAs juntas por 1 h = 1 h no dia, com 1 h em cada projeto.

### 4.5 Ligar a integração

- Desligada por padrão. Configurações → IA → **Conectar Claude Code**: mostra o que muda, faz cópia do arquivo e acrescenta só os hooks do focusbrew. **Desconectar** remove só eles.
- **Conectar agentes do OpenBot:** você escolhe as pastas, e o app grava em `.claude/settings.local.json` de cada uma.

## 5. Segurança

- Escuta só em `127.0.0.1` e mantém a checagem de `Host` que já existe. [Código] A API atual não tem token; as rotas novas exigem.
- **Duas chaves diferentes.** A do hook fica na configuração do Claude, então a IA consegue lê-la. Ela só cria pedidos. Aprovar exige a chave do app, guardada no cofre do Windows. Isso dificulta que a IA aprove a si mesma, mas não protege contra um programa malicioso já rodando com o seu usuário.
- Nenhum log ou banco guarda comando, pergunta, resposta ou texto da conversa. Só pasta, estado, horário e nome da ferramenta.
- Corpo acima de 32 MB é recusado e o pedido segue no app de origem. Comando nunca é cortado sem aviso.

## 6. Entrega

| Fase | Conteúdo | Quem | Aceite |
|---|---|---|---|
| 1a | Rotas, chaves, estados, `ai_sessions` | thomas | S1, S3; testes da máquina de estados |
| 1b | Indicador, avisos, Configurações, relatório | pedro | S1, S5; conectar e desconectar sem perder configuração |
| 2 | Permitir e negar | thomas + pedro | S2, S4; resposta no terminal limpa o widget |
| 3 | Responder perguntas | thomas + pedro | S2 com uma, várias e texto livre |

Cada fase é um PR para `dev`, validado por `testes` e revisado por mim. O merge é seu. A Fase 1 começa pelos três itens de "Falta verificar". Se um falhar, paro e volto com a alternativa.

## 7. Decisões para você

1. Aprovar a spec como está ou pedir mudança.
2. Começar agora ou depois de `dev` → `main`. **[Sthevan]** tinha pedido para começar depois. Recomendo manter: instalar a beta, levar a 0.8.1 para `main` e então abrir a Fase 1.
