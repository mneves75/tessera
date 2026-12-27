# Track H — Tessera-only screens lead with what matters (ticket 07)

Branch `overhaul/ticket-07`, from `overhaul/0.9.0` at `59148c57`.

Scope: Tessera-only surfaces only. Notepad++'s generated menus, its dialogs and behaviour
(`docs/spec/`), its formats, the shared dialog pieces in `crates/tessera/src/dialog.rs` (the
Notepad++ dialogs use them too), Zed and `vendor/zed` are untouched. Behaviour is unchanged: no
command, shortcut, filter, ranking, scope, save path or prompt answer moves. Each surface keeps its
language (Tools › Tessera and the AI panel in English; Agents Notes and the agent panel in pt-BR).

What never goes, whatever its size: permission prompts and everything they show (title, kind,
input, size line, the long-input warning, every location and the "fora da cópia" marks), the AI
panel's provider disclosure and Agent mode's scope line, hidden-character warnings, the agent
setup's note/excluded count, units (pt, B/KB, UTC), deletion kinds in the review, and the Lixo's
"Restaurar com Enter" (a click there restores, not opens).

Verdicts: **stays** (already first or decision-critical), **moves**, **merges**, **goes**,
**demoted** (kept, drawn secondary).

## 1. Tools › Tessera — Command Palette (`tessera_modals.rs`, `CommandPaletteModal`)

Task: find a command and run it.

| Element | Verdict | Reason |
|---|---|---|
| Title "Command Palette" | stays | Matches the menu item that opened it. |
| Query field (focused) | stays | The task's input; first. |
| Row text "`label  —  category`" in one run | **demoted** | The label is what the user scans for; the category path (`Edit › Line Operations`) only disambiguates. Label in default colour, category after it, small and muted. Search key and ranking unchanged. |
| 18-row cap, keyboard selection | stays | Behaviour. |

## 2. Tools › Tessera — Open File by Name (`OpenFileModal`)

Task: find a file and open or activate it.

| Element | Verdict | Reason |
|---|---|---|
| Title, query field | stays | As above. |
| Row "`name  —  /full/path/name (open)`" | **demoted + merges** | The full path repeated the file name (duplicate). Name first; the parent folder, small and muted, disambiguates. "(open)" and "(untitled)" stay, muted, because they tell the user the row activates a tab instead of opening from disk. The search key is built from exactly the same text as before, so matching and order are unchanged. |

## 3. Tools › Tessera — Pattern Playground (`PatternPlaygroundModal`)

Task: test a Boost pattern (and replacement) against sample text.

| Element | Verdict | Reason |
|---|---|---|
| Title "Pattern Playground (Boost.Regex)" | **goes → "Pattern Playground"** | Matches the menu item; the engine is named again by the cheat sheet. |
| Pattern, Replace, flags, sample | stays | The task's inputs, in task order. |
| Empty-pattern line "Type a Boost regular expression to test live." | **goes** | Helper text; the empty Pattern field and the title say it. |
| Error, "`N match(es)`", capture lines, "Replace preview: …" | stays | The result the user came for. |
| Boost cheat sheet | stays (already last, XSmall, muted) | Required by `docs/specs/bbedit-features/spec.md` §6 (MAC-REGEX-1). |
| Close | stays | Visible dismiss; Escape also works. |

## 4. Tools › Tessera — Highlight Patterns (`HighlightPatternsModal`)

Task: see the rules, switch or delete one, add one.

| Element | Verdict | Reason |
|---|---|---|
| Title "Highlight Patterns (Persistent Live Highlights)" | **goes → "Highlight Patterns"** | Matches the menu item; the parenthetical is a tagline. |
| Rule list (toggle, Delete) | **moves to the top** | The manager opens to manage what exists; it sat under the add form and the buttons. |
| Name, Pattern, Regex (Boost), Match case, colour choices | stays (now after the list) | The add form, in field order. |
| Error line | stays | Next to the form whose save produced it. |
| Add Rule, Close | **moves** to the end, right-aligned; Add Rule drawn Filled | The form's primary action reads as primary; dialog convention. |

## 5. Tools › Tessera — tool prompts (`ToolPromptModal`)

Task: give a text tool its arguments and run it.

| Element | Verdict | Reason |
|---|---|---|
| Title "Paste Using Unix Text Filter" | **→ "Paste Using Filter"** | Matches the menu item the user chose. |
| Title "CSV / TSV Column Operations" | **→ "CSV / TSV Columns"** | Matches the menu item. |
| Title "Canonize (Lookup-Table Batch Replace)" | **→ "Canonize"** | Matches the menu item; the table field's label already states the format (duplicate). |
| Other titles | stays | Already the menu labels. |
| Field labels, mode choices, checkboxes (including "unchecked = extract to new tab") | stays | Each changes what Run does. |
| "Lookup table (find<TAB>replace or find => replace per line)" | stays | The input format: decision-critical. |
| Saved Text Filters label and buttons | stays | Tells the user these run a saved filter instead of the command. |
| Run | **demoted Cancel / Run drawn Filled** | The primary action reads as primary. |

## 6. AI panel (`ai_panel.rs`)

Task: write an instruction, ask, then act on the answer or a proposed edit.

| Element | Verdict | Reason |
|---|---|---|
| "Requests go to the model provider pi is set up with." (until the first ask) | stays | Privacy disclosure: where the text goes. |
| Instruction field | stays | The task's input. |
| Ask pi / Stop | **moves** up, beside the instruction's controls, drawn Filled | The primary action sat under every proposal and the permission prompt, far from the field it sends. |
| Agent: <backend>, Agent mode: On/Off | stays (same row, after Ask pi) | Each changes what Ask pi does. |
| Agent mode scope line (warning colour) | stays | States which documents the agent may edit. |
| Proposals (title, diff, hidden-character warning, Apply / Review full diff / Reject) | stays | Decision content. |
| ACP permission prompt | stays | Security control. |
| Answer, hidden-character warning, Replace / Copy, status | stays | Result and its actions. |

## 7. Agent panel (`crates/agent_panel`)

Task: start a sandboxed run, talk to the agent, answer its prompts, review and apply its changes.

| Screen | Element | Verdict | Reason |
|---|---|---|---|
| Idle | Iniciar (Filled) | stays | The only action. |
| Starting | "Iniciando…", Cancelar | stays | State and its only action. |
| Failed | The error, Tentar de novo | stays | What went wrong and the recovery. |
| Thread | User/assistant rows, "Raciocínio" (collapsed) | stays | The conversation. |
| Thread | Tool row: title, status | stays | What ran and where it stands ("Aguardando permissão", "Falhou"). |
| Thread | Tool row: kind ("Edição", "Comando") | **demoted to a tooltip** | At 320 px the kind and status squeezed the title to "git sta…" (before capture `320-permission.png`). The title names the action; the kind stays one hover away, and a waiting call's permission prompt still shows it in full. |
| Thread | "Plano" box | stays | Small, muted header over the plan it labels. |
| Permission | Everything | stays | Security control (ADR 0022); never shortened. |
| Review | "Revisão", file rows, Adicionada/Modificada/Removida, Link/HTML chips, diff, Descartar/Aplicar (Filled) | stays | Each is decision-critical; the header separates the review from the thread above. |
| Review | Applied/undone/error lines, Desfazer | stays | Outcome and its only action. |
| Composer | Field, error, mode chip (Perguntar/Editar), Enviar/Cancelar | stays | The mode chip tells whether the agent may edit. |

Only the tool row changes; every other state already leads with its task.

## 8. Agents Notes — Biblioteca (`crates/agentnotes/src/library.rs`)

Task: find a note and open it; manage notes (pin, exclude, rename, trash, restore).

| Element | Verdict | Reason |
|---|---|---|
| Header: vault name | stays | Which vault this is. |
| Header subtitle "Cofre" under the vault name | **goes** | A secondary label; the panel is the vault's list. |
| Header in the Lixo: "Lixo" + "Restaurar com Enter" | stays | A click or Enter there restores; the user must know before acting. |
| Lixo / Notas, Ajustes buttons | stays | Navigation. |
| Search field, list, pin and lock icons | stays | The task. |
| No vault: icon, "Nenhum cofre aberto", Abrir pasta… | stays | State and its action. |
| No vault: "Escolha uma pasta de notas para começar." | **goes** | Repeats the button below it. |
| Loading: "Lendo o índice do cofre." | **goes** | Repeats "Carregando notas…". |
| Empty Lixo: "Notas movidas para o Lixo aparecem aqui." | **goes** | Helper text. |
| No notes: "Escreva na busca para filtrar ou crie uma nota com ⌘N." | **→ "Crie uma nota com ⌘N."** | The search half was wrong when a search had just emptied the list; the shortcut is the action. |
| Error: message + "Abra outra pasta ou tente de novo." | stays | The only recovery guidance (the state has no button). |

## 9. Agents Notes — other windows

| Screen | Verdict | Reason |
|---|---|---|
| Ajustes (`ajustes.rs`) | stays | Title + Fechar, then font (with Aplicar), size (pt), theme, vault, agent panel link; each row one setting, labels small and muted already. |
| Histórico de versões (`versions.rs`) | stays | Title, the note's name, rows of "date · size" with Restaurar. Timestamps stay in UTC (changing to local time is a behaviour change, out of scope). |
| Conflict (`conflict.rs`) | stays | No view: one notice naming the note and where the edits went; every word is decision-critical. |
| App notices (`app.rs`) | stays | One-line notices, already minimal. |
| Preview chrome (`preview/view.rs`) | stays | Sumário (N) toggle and Voltar ao editor; the image zoom shows the alt text and Fechar. |
| Agent setup (`agent/mod.rs`) | stays | Agente, Escopo, the count of notes that go and are excluded (security-relevant), Modo, Iniciar. |

## Captures

Only `crates/agent_panel` has a capture path (`tests/screenshots.rs`, Metal headless). The
Tools › Tessera modals, the AI panel and the Agents Notes windows have none; building one would
need a full Tessera/Agents Notes workspace in a headless Metal app, beyond this ticket. Their proof
is the build, clippy, and the crates' view tests listed in the ticket comment.

Captures live outside the repository under
`~/Library/Developer/Tessera/wt-07-captures/`, at the default width (640 px) and a
narrow one (320 px), 720 px tall:

- `before/agent_panel/{640,320}-{idle,starting,failed,review,diff,permission}.png` — at `59148c57`.
- `after/agent_panel/{640,320}-{idle,starting,failed,review,diff,permission}.png` — at this branch.
  Changed: `review`, `diff` and `permission` (the tool rows show "Editar a.md" / "git status"
  whole, without the kind); the permission prompt is identical, kind included.
