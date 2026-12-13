# rterm

Cross-platform GPU-accelerated terminal emulator written in Rust, with a Lua
plugin host.

## Status

Working MVP. The full pipeline runs end-to-end: PTY → ANSI/VT state machine →
GPU renderer → window. Tabs and BSP-split panes are wired. Lua plugins observe
~70 events and call ~50 actions. Workspace ships **640+ unit tests**,
`cargo clippy -- -D warnings` is clean.

## Target platforms

- **Linux** (X11 + Wayland) via winit + wgpu (Vulkan/GL)
- **macOS** via winit + wgpu (Metal)
- **Windows** (ConPTY) via winit + wgpu (DX12)
- **WSL2** — autodetected; defaults to GL backend + Fifo present mode to avoid
  Mesa Vulkan stalls. Override with `WGPU_BACKEND` / `WGPU_PRESENT_MODE`.

## Features

- Full VT/ANSI parser: SGR (16/256/truecolor + underline styles + reverse +
  blink + strike/overline), cursor motion (CUU/CUD/CUF/CUB/CUP/HVP/CHA/VPA
  /CNL/CPL), erase (ED/EL/ICH/DCH/IL/DL/ECH), scrolling (SU/SD/RI/IND/NEL),
  save/restore (DECSC/DECRC + CSI s/u + ?1048), DECSET/DECRST including
  alt-screen, bracketed paste, mouse tracking (X10 / button-event /
  any-event / SGR / SGR-Pixels ?1016), alternate scroll (?1007),
  focus reporting, synchronized output (DECSET ?2026), reverse screen
  (DECSCNM / ?5).
- **Kitty keyboard protocol** (progressive enhancement): `CSI > flags u`
  push / `CSI < u` pop / `CSI = u` set / `CSI ? u` query, per-screen flag
  stack. When an app enables it (neovim / helix / fish), keys are encoded
  in the unambiguous `CSI … u` form — Ctrl+letter, Escape, Shift+Tab and
  friends stop colliding with legacy control bytes. Functional keys reuse
  the xterm modifier form; text/event/repeat fields honoured.
- **OSC**: 0/1/2 (title) · 4 (palette query/set) · 7 (cwd) · 8 (hyperlinks
  with auto-detect) · 9 (single-arg notifications + 9;4 progress + 9;9 cwd) ·
  10/11/12 (default fg/bg/cursor color + query) · 52 (clipboard write) ·
  99 (kitty notification) · 104/110/111/112 (palette reset) · 133 (shell
  integration A/C/D) · 633 (VS Code shell integration) · 777 (urxvt notify) ·
  1337 (iTerm2: CurrentDir / ClearScrollback / notify=).
- **Renderer**: winit + wgpu + glyphon (cosmic-text). Background quad pass for
  per-cell colour + cursor block + hyperlink underline + search-match
  highlight. Truecolor everywhere; bold-brightens-base-16 follows xterm.
- **Inline images**: iTerm2 (`OSC 1337 ;File=`), Kitty graphics (`APC G`)
  and Sixel (`DCS q`) protocols — PNG / JPEG / GIF decoded and drawn over
  the cell grid with placement scaling and z-order. **Animated GIFs play
  back** frame-by-frame on an event-driven timer (the loop stays idle when
  nothing is animating). Decode caps refuse memory-bomb payloads.
- **Tabs + BSP-split panes**: horizontal and vertical splits, zoom (tmux-style),
  swap, spatial focus, drag-reorder of tabs.
- **Profiles / SSH**: `[[profiles]]` presets bundle a `program` + `args`
  (the classic case being `ssh user@host`), `cwd`, `env` and `theme`.
  Launch one with `rterm --profile <name>`, enumerate them with
  `--list-profiles`, or pick "New tab with profile…" from the command
  palette.
- **Selection**: drag / double-click word / triple-click line, clipboard
  copy via `Ctrl+Shift+C` (no auto-copy).
- **Search overlay**: literal + regex, forward / backward, `Esc` exits.
- **Broadcast input**: `toggle_broadcast` sends every keystroke to all panes
  in the active tab at once (iTerm2 / tmux synchronize-panes); a
  `⇉ BROADCAST` marker shows in the status bar while active.
- **Syntax highlighting**: WindTerm-style client-side regex rules recolour
  terminal output (URLs, IPs, UUIDs, hex, `ERROR`/`WARN`/`INFO`, quoted
  strings, numbers) — applied only to default-coloured text, so it never
  fights `ls --color` / `bat` / TUIs. Built-ins + custom rules via
  `[highlight]` in `config.toml`; hot-reloadable.
- **Scrollback**: bounded ring per pane, viewport navigation with
  `Shift+PgUp/PgDn/Home/End`, single-line and half-page actions, programmatic
  scroll-to-line via plugins, scrollback save.
- **Command history**: commands are captured per shell-integration context
  into a bundled SQLite store and offered back as a fish-style suggestion
  popup — debounced, scrollable, tunable via `[history]` (`popup_rows`,
  `popup_debounce_ms`, `min_prefix_len`). Opt-in `redact_pasted` keeps
  pasted secrets (passwords, tokens) out of the store.
- **Hot-reload**: `config.toml`, `init.lua`, `plugins/*.lua` all watched.
  Changes are picked up without restart; plugins receive a `reload` event.
- **Session restore**: optional `restore_session = true` writes
  `$XDG_CACHE_HOME/rterm/session.toml` on exit and re-opens the same
  tabs / cwds next start.

## Optional Rook panel

![Rook explaining a sample PostgreSQL connection error in rterm](docs/rook-left.png)

[Dock on the right](docs/rook.png) · [Dock at the bottom](docs/rook-bottom.png) · [Settings](docs/settings.png)

On macOS the default tab strip shares the title bar with native window
controls. These previews capture only the application layer.

Click **Rook** or press **Ctrl+Shift+A** to expand or collapse the panel.
The **<<** button in the lower right collapses it too. The shell gets the space back while
the draft and answer stay in memory.

Rook, Settings and the tab name editor use egui on the terminal's existing
GPU surface. Click to position the caret or drag to select text. Use
**Cmd** on macOS and **Ctrl** elsewhere with **A**, **C**, **X**, **V**
and **Z** for select all, copy, cut, paste and undo. Questions wrap and
scroll automatically. **Shift+Enter** inserts a line break and **Enter**
sends the question. Terminal input still goes through the active shell.

The [empty panel](docs/rook-start.png) keeps examples out of the way.
Click the input or press **↓** in an empty draft to browse
[prompt suggestions](docs/rook-hints.png). Typing filters the list locally.
Scroll through the four visible rows or use **↑/↓** to select a prompt.
Click, press **Tab**, or press **Enter** on a highlighted row to fill the
draft without sending it. **Esc** dismisses suggestions.

The panel opens on the left by default. Choose **☰ → Settings… → Rook**
to move it left, right or below the terminal. **R** cycles positions
while Settings is open. Drag the divider to adjust its size.
The position is saved as `rook_dock` in the `[appearance]` section.
`RTERM_ROOK_DOCK=left`, `bottom` or `right` overrides it at startup.
Narrow windows can switch to the bottom automatically.

### Parallel chats

Each chat stays bound to its original terminal pane by a stable identifier.
Switching terminal tabs or splits selects the most recent chat for that pane.
The **+** above the conversation creates a separate chat for the same pane.
Select a chat to return to its terminal. Double-click its title to rename it.
Clear the name to restore the automatic title. Each **×** closes just that
chat, leaving the terminal running. Closing the last chat hides the sidebar.
Switching to a pane without a chat leaves an empty composer until you type
or click **+**.
Each chat has its own draft, editor selection, policy, permissions and history.
Use **Ctrl+Tab** and **Ctrl+Shift+Tab** in the editor to change terminal tabs.

[Example with two Rook chats](docs/rook-chats.png)

A spinner on a chat tab indicates activity. An amber **!** means Rook
needs your input. A dot marks an unread update. While you read earlier
messages, the strip above the composer keeps the current step in view.
Hover for the full destination. Click the strip to jump to the latest
message without approving anything or losing your draft.

[Running and waiting for approval in two panel sizes](docs/rook-status.png)

Starting another draft, changing tabs, hiding the dock and losing window
focus leave running requests intact. Automatic actions can run in the background
on their original pane. Closing that pane ends its terminal chat.
The last explicitly selected policy is saved as `appearance.rook_policy`
and initializes new chats, including on restart. This includes Autonomous
and Free. Existing chats keep their own policies. Screen access stays local
to each chat and starts disabled unless a selection was attached.

Tab navigation runs locally, including without a configured model. Try
`Найди мне вкладку с nginx`, `Переключись на вкладку 2` or `/tab` for the
list. Search covers tab names, pane titles, available working directories,
foreground processes and visible text. A unique match focuses that pane.
For ties, click a result or use **↑/↓** and **Enter**.
In terminal mode, other questions use a separate `rook ask` process only on submission.
No agent installation is required to use the terminal. Set `RTERM_ROOK=off`
to hide the button and release the shortcut, or set it to the path of a
Rook executable. The optional Apple Silicon `with-rook` zip includes an ad hoc signed, unnotarized rterm.app with both helpers. The standalone archives still work without an agent. On macOS, rterm first checks for a bundled `rook` in Contents/MacOS. Otherwise it looks up `rook` on PATH. Use [Rook 0.23.2](https://github.com/ASlava12/rook/tree/24b033d9d5977c2bf23315f83fc55d95142b269a) with its matching daemon for project sessions. The CLI needs
`ask --mcp-stdio` and `check-command`. Use `./run-with-rook.sh` with the
two sibling checkouts to build both. Select a model with tool calling support.

The scrollable chat keeps the last 50 completed exchanges in memory for
each chat. Each terminal request can include up to six recent exchanges from the
same pane (12 KiB budget), including command delivery status. Local tab searches
and errors are excluded. Raw screen snapshots are never replayed. Replies based
on a one-time attachment are omitted from later requests. Replies based on
continuous screen sharing are omitted when sharing is off. Use
**Очистить историю** in the policy menu to clear them. Only the current
proposal has delivery controls. Click **<<** to collapse the panel.

After Rook checks a shell command or a line in a supported interpreter
with task screen access, click **Вывод** next to its status to inspect
the recorded output. It can contain sensitive text. When the primary grid
contains both command boundaries (OSC 133/633 C and D at line boundaries,
or the matching pair of optional `printf` markers), the local viewer includes
scrollback up to the first 2,000 rendered rows or 128 KiB. Otherwise
(including expired markers) it uses the visible excerpt
(up to 32 KiB). **К первой ошибке** jumps to likely diagnostic lines
locally, even with automatic sharing off. Use the arrows to cycle through them.

Automatic verification uses only the visible excerpt by default. In the
policy menu with **Приложить экран** and **Разбирать результат** enabled,
**Передавать ошибки из прокрутки** allows this chat to include up to eight
distinct matching excerpts (512 bytes each) from the marked capture after
a nonzero exit. These lines can include secrets. The **Экран+** label
indicates this setting. A one-time or task screen grant alone does not
enable it. Rook can cite these lines to diagnose failure. They cannot
establish success.

[Example of jumping to an earlier build error](docs/rook-errors.png)

Search locally with **⌘F** or **Ctrl+F**, copy a page or the entire capture,
or choose **Спросить Rook**. Submitting that separate question sends the
current page (up to 8 KiB), command and exit status with the question. It uses a read-only
request with no live screen, chat history or terminal controls. **Esc**
closes the viewer and cancels any pending side question. The main task
and draft are independent. Excerpts stay in the open chat's memory and
are omitted from chat snapshots, forks and later prompts. Full-screen
editor contents and SSH login banners are excluded.

[Example command result and its searchable excerpt](docs/rook-output.png)

Choose the policy in the Rook panel. It applies to the current pane.

| Policy | Command delivery |
| --- | --- |
| Read only | Text replies only, including command examples. |
| Assist (default) | Review the [command proposal](docs/rook-command.png). **Вставить** or **Ctrl+Enter** inserts it. Click **Выполнить** to send it with Enter instead. |
| Autonomous | Allowed commands run in the original pane, including over SSH. Direct input streams require confirmation. |
| Free | Same command policy checks. Direct input streams run automatically, even in an unknown application or at the shell. |

The **Приложить экран** checkbox in the policy menu attaches the visible text or selection independently
of the policy. It starts off unless text is selected when first opening Rook.
When sharing is off, the model can request terminal text via MCP.
Check for secrets before sharing up to 32 KiB from the current pane. Recognized explanation requests use read-only
delivery even in automatic modes. Rook is instructed to interpret the
latest visible output before proposing additional diagnostics.
Select **Read only** for a guaranteed explanation without terminal input.

Automatic shell execution requires a
single-line action and an explicit allow decision from Rook for the selected
stance. A decision to ask requires explicit confirmation. A denial, a
read-only Rook configuration or a failed check prevents delivery.
Changes to the target, input, foreground process group or output, as well
as broadcast mode or an alternate screen, block shell command delivery.

Commands use the active shell's permissions, outside Rook's tool sandbox.
In Free, direct input can execute commands without going through the command checker. The model
can misinterpret a request or untrusted screen text, and a single shell line
can perform multiple operations. Use automatic execution only at an idle
prompt in a trusted session. Enable output sharing only when the visible text is safe to send.

Use **Ctrl+U** to clear and **Esc** to cancel a request, proposal or result
list, or to return keyboard focus to the terminal.

### Working with terminal output

The **+** menu and autocomplete offer one-time attachments. Put the tag at
the start of the question. These requests always use read-only delivery.

| Prefix | Text sent to the model |
| --- | --- |
| `@screen` | Visible rows of the active pane, including the current scroll position |
| `@selection` | Selected text only |
| `@tab 2` | Visible text in the focused split of tab 2, without switching tabs |
| `@last` | Last marked command output, bounded to 1,000 rows and 32 KiB |

Shell integration (OSC 133 or 633) provides command boundaries and exit
codes. Without markers, rterm watches the original terminal for a stable
prompt and checks for common errors, including missing commands over SSH.
Rook treats silence and finish markers without a valid code as unknown status.
Waiting uses the task's remaining time budget (15 minutes by default).
Use `/budget 32 30 0` before starting to allow 30 minutes, or extend the
current task in the chat by up to five minutes at a time (240 minutes total).
The chat shows time since output and time left. Canceling observation or
reaching the deadline leaves the process running. New input in that pane
also ends observation. Editing a draft or changing tabs does not.
After manual authentication, use `/continue` for a paused multi-step task
if the original connection is still available.

Run `python3 tests/rook_terminal.py` with the local Rook SSH fixture image
to capture and replay the output of a 63-second SSH command. The fixture
uses ash and checks both prompt status without OSC and a long command
with explicit OSC 133 markers.

For exact status codes in a plain SSH session, wait for the remote shell
prompt and choose **+ → /shell bash** or **+ → /shell zsh** in Rook. Submit
the shortcut, review the fixed hook and click **Выполнить**. The hook runs
in that pane and emits OSC 133 markers until you exit the shell. It does
not edit startup files or require a remote agent. Skip this step if your
prompt already emits shell integration markers. The shell can retain the
setup command in history. Bash 4.4+ and Zsh also mark command starts for
timing and `@last`. Older Bash versions provide exit codes only.

For BusyBox ash or dash, or if the connection filters OSC, choose
**+ → /shell sh** at the shell prompt and approve the displayed command.
It adds a visible `[rt:PID:status]` suffix to PS1 until you leave the shell.
For example, `[rt:15:127]` reports exit code 127 from shell 15. Rterm
compares the shell ID before and after each command, including a return
from an editor launched during the task. This requires a shell that
expands `$$` and `$?` in PS1 without resetting the previous command status.
The prompt is terminal text that programs can imitate. Use this on trusted
hosts only. A missing matching prompt can leave the task waiting until
its time budget expires. This mode does not provide timing or `@last`.

For a trusted POSIX shell without startup integration, open the Rook mode
menu and enable **Код выхода · sh/bash/zsh** for the current chat. This is
off by default. When running supported literal commands such as `test -d /srv`,
`docker ps -a`, `kubectl get pods -A` or `cargo test`, rterm adds fixed
`printf` markers on the same input line, preserving the exit status for
the next command. The markers and extended line are visible in terminal
history. The result uses a fresh ID for each command. A missing or
conflicting status cannot confirm success. As with prompt tags, the
remote host can imitate terminal output. Avoid this option with custom
shell syntax or aliases.

Without OSC, rterm looks back up to 10,000 rows for the matching start
marker. With task screen access it can show the marked output locally
and, if **Экран+** is also enabled, use selected error lines for diagnosis.
Managed tmux splits use their own visible rows. Markers may wrap across
rows, including during background verification. With both **Экран+** and
**Код выхода · sh/bash/zsh**, a failed command whose start marker scrolled
offscreen can also be inspected in an active or background split. rterm
opens a short-lived read-only SSH channel to the same managed host. It
uses tmux and awk to look back up to 2,000 rows and return only the output
between this command’s markers (up to 256 KiB including styling). The
normal local viewer and 4 KiB diagnostic limits still apply. The model
does not receive the full log. If access fails, the markers are ambiguous,
or the output exceeds the transfer limit, verification uses the visible
excerpt without rerunning the command.

Plain insertion, raw input, SSH login, editors, quoted arguments and
pipelines retain their original bytes. For wider coverage use the
`/shell` integration. Run `python3 tests/rook_receipt.py` with the SSH
fixture image to test ash, Bash and Zsh with the local Rook binary.

### MCP screen access and Lua code mode

Rook discovers two read-only MCP tools over private pipes. Each decision
can read a snapshot once. Rook removes both tools before asking the model
to choose an action. A follow-up with fresh output already attached skips
tool discovery. The tools see a snapshot of the original pane at the start of
that step. There is no network listener. The model receives no initial
snapshot by default. With continuous access enabled, action requests
include the current screen immediately. If a model requests access using
a structured reply instead of a native tool call, the chat shows the same
permission prompt and continues after approval. It can call `read_screen` for terminal text or
`select_screen` to compute a smaller result locally. For example, try
`Сколько строк с ERROR на экране? Используй Lua.`

```lua
local count = 0
for _, line in ipairs(lines) do
    if contains(line, "ERROR") then count = count + 1 end
end
return tostring(count)
```

The Lua 5.4 environment has no filesystem, network, shell, module loader or
terminal input. Code is limited to 4 KiB, the Lua allocator to 2 MiB and
returned text to 8 KiB. An instruction hook limits execution to roughly
500,000 instructions or 100 ms. A selection can still include sensitive
text. Inspect the preview and code before approving.

* **Один раз** shares the preview for a read-only answer.
* **На задачу** allows subsequent live screen reads for this task, including
  after a command or key press. It ends on completion, cancellation or error.
* **Отказать** cancels the request without sending the snapshot.
* **Приложить экран** and **Разбирать результат** together allow continuing
  access in this chat. Explicit one-time attachments never grant that access.

[Screen permission example](docs/rook-mcp.png)

### Large logs in terminal chats

Ask directly in a terminal chat. Common Russian and English questions
select read-only log tools automatically.

| Request | Input |
|---|---|
| `Сгруппируй ошибки в логах и покажи частоту` | Retained scrollback and visible rows of the bound pane |
| `Count timeouts in the last 100000 lines of "/tmp/app 1.log"` | Local UTF-8 file |
| `Найди ошибки в user@server:/var/log/syslog` | Remote file over a separate OpenSSH connection |
| `Следи за ошибками в логах 20 секунд` | New primary terminal rows during a short watch |

Use an absolute path, quoted if it contains spaces. When SSH is detected,
specify the remote host or say `локальный файл` for a file on this computer.
The explicit forms `/logs question`, `/logs file /path question` and
`/logs ssh user@host /path question` still work. The host can be an
SSH config alias. Remote reads require a trusted host key, noninteractive
authentication and Python 3.9+ on a POSIX host. A fixed reader streams bytes
over SSH to the local scanner. It does not type into the interactive session.
Use a file for managed tmux or full-screen applications.

The model receives your question and a fixed set of read-only tools. The
source comes from your request. Review each result before sharing it, including
in Free mode. Denying a result stops the request. Previously approved results
have already been sent. Normal screen grants do not cover history or files.
Keep using `@screen` for just the screen. Explicit scrollback questions and
phrases such as `Проанализируй логи` also select the log reader.

- `read_scrollback` and `read_log_file` return pages with a zero-based offset.
  Terminal history is frozen on first read, rejoins soft wraps and masks
  concealed cells. It is limited to 32 MiB and the configured scrollback
  (10,000 rendered rows by default). File pages reopen the file.
- `search_logs` counts case-insensitive literal matches across the requested
  range and returns bounded examples. `aggregate_logs` groups normalized
  512-byte prefixes and reports overflow beyond 2,048 groups. Counts by group
  are approximate. Record numbers start at one inside the selected range.
- `analyze_logs` uses the restricted Lua environment above. Return a line
  callback and a summary callback as in [count.lua](tests/fixtures/count.lua).
  The streaming budget is about 100 million instructions and 60 seconds.
- `watch_logs` observes new completed lines for 1–30 seconds and returns a
  summary at the end. Only one terminal observer runs per pane. A second
  watch, switching to the alternate screen or overflowing the queue interrupts it.

Add `одним числом` or `count only` to allow a single counting call with
no sample rows and no custom Lua. Other log questions allow up to four
tool calls in 180 seconds including approvals.
Each scan allows up to 60 seconds, 4 GiB and 64 KiB per record including LF.
Use `last` to select the tail (up to 10 million records). Older rows evicted
from terminal history can only be analyzed if preserved elsewhere.

Run `python3 tests/rook_logs.py` with the disposable SSH fixture to exercise
100,000-line scans, MCP previews and Lua through the real Rook CLI.

### Following a request

**Ход работы** shows elapsed time, MCP reads, permission requests, command
checks and terminal waits. Expand the tool name beside a completed step to
see its events. The log stays in the chat and is excluded from model context.
A malformed response gets one format retry per task. A one-time snapshot
is never sent again for this retry. Prose is never executed as a command.

[Example timeline with a simulated provider](docs/rook-progress.png)

### Multi-step tasks and interactive applications

The original goal stays with one pane. Each shell step is checked by
`rook check-command`. After a stable prompt, shell exit marker or transition
to a full-screen application, Rook can decide the next step from fresh
output. For example, a remote editing task can connect via SSH, launch
Vim at the remote prompt, insert Unicode text and verify the buffer.
SSH prompt detection is heuristic. An unchanged prompt cannot confirm
a remote connection. Check the target before allowing changes.

Assist asks before every input. Autonomous and Free can send input in
recognized applications. In unknown programs, use `send_input` for direct control.
Supported actions include waiting, refreshing the screen, named keys and
literal UTF-8 text in Vim and nano (up to 4096 bytes). Multiline
`type_text` needs bracketed paste enabled by the editor. Managed tmux
supports single lines only because the outer terminal cannot confirm the
inner paste mode. Detected dialogs block buffer input. Vim returns to
normal mode after insertion. In a screen-enabled task, Rook checks for
a new visible occurrence before proceeding. Wrapping or scrolling can
leave the result unverified. In that case the task pauses to avoid
duplicate input. Insertion does not save the file.

Run `python3 tests/rook_editor.py` with the SSH fixture to check both
editors over SSH, including blank lines, indentation and Cyrillic text.

The agent can search in editors and pagers, quit a monitor, or exit an
editor. A request such as `Теперь выйди из vim без сохранения` uses Vim's
quit action. In nano, rterm waits for the save prompt before declining.
Once the shell prompt returns, the task can continue in the same pane.
The next decision receives visible output and an exit code when available.
An authentication prompt requires manual input. If the SSH process changes
or a disconnect is detected during the task, automatic continuation stops.

For line interpreters, Rook recognizes common Python, Node.js, Lua,
SQLite, MySQL and psql prompts. The panel distinguishes a fresh prompt,
partial input and a multiline continuation. After submitting a line Rook
waits up to 30 seconds for the next prompt. Verification uses new visible
output between the echoed line and the next prompt. Missing echoes,
custom prompts and scrollback can leave the result unverified. The
`exit_application` action sends Ctrl+D only at an empty recognized
primary prompt. It uses the same permissions as direct input.

Run `python3 tests/rook_repl.py` with the local SSH fixture to exercise a
live Python interpreter including multiline input, errors and exit. On
POSIX with Node.js and SQLite installed this also replays local PTY traces.

For other programs and interactive prompts, `send_input` sends the exact
UTF-8 string, including control characters, with no trailing Enter added.
For example, `{"tool":"send_input","text":"abc\u001b[B\r"}` types abc,
Down and Enter. The preview escapes control characters. Each stream
(1–4096 bytes) requires confirmation in Assist and Autonomous. Free sends
it immediately after task access is granted. Screen sharing and direct
input are separate permissions. Read-only
requests cannot send input. The MCP screen tools remain read-only.

The terminal agent can propose a checklist, update progress, and inspect
recent results. It retains up to 24 recent step labels (12 KiB) and eight
result summaries in a running task. After acting, it must cite a matching
screen excerpt or exit code. The ordinary returning shell prompt is
excluded from command evidence. A changed prompt after SSH login can
still establish the connection. A nonzero exit code prevents a verified
success report. Without a code, common error text such as “command not
found” triggers the same check. This heuristic can also match log lines.

A missing or inconsistent citation triggers one verification pass. Rook
can propose a different authorized step, report a diagnostic finding with
matching evidence or pause. Repeating an unsupported claim pauses the
task. Screen reads, waits and plan updates do not reset the repeated
command check. The model still decides whether the evidence is relevant
to the whole goal. Direct input streams do not provide shell exit codes.

Run `python3 tests/rook_verification.py` from the repository root with a
debug Rook binary to exercise recovery through `rook ask` and a local
test provider. The SSH trace test also checks rejection of a false
success report after exit 37.

| Terminal command | Effect |
| --- | --- |
| `/plan GOAL` | Request a read-only plan. Review the steps, request edits or approve a fresh task under the selected policy. |
| `/budget` | Show the current tab's limits. |
| `/budget 32 15 0` | Set steps, minutes and token threshold. Defaults are 32 actions, 15 minutes and no token threshold. |
| `/cost` | Show reported input and output tokens for the last terminal task. |
| `/tasks` | Inspect the paused task in this chat. |
| `/continue` | Reassess the goal in the same pane with a fresh budget and the same policy. |

The token threshold is checked after a model round, including its MCP
calls. A round can exceed it. When a threshold is set, missing usage
pauses delivery. Use a matching Rook build for token reporting.
During a task with screen access, send an ordinary message to steer
the next step. An outstanding model decision is discarded if it predates
the update. An already running terminal command continues.
Press Esc in the agent panel to stop. A paused goal and its user updates
stay in this chat in memory. Resuming does not replay input or restore
a previous screen permission. Check the terminal before continuing,
especially if a command may still be running.

[Local simulation of SSH with real Vim and a test model](docs/rook-steps.png)

### Chat history and branches

In Settings, turn on **Восстанавливать чаты Rook при запуске** or set
`terminal.restore_rook_chats = true`. The default is off. On a clean exit,
rterm writes one unencrypted JSON file per window under
`$XDG_CACHE_HOME/rterm/rook-chats-v1` (default `~/.cache/rterm/rook-chats-v1`).
Files are created with mode 0600 on Unix. The next enabled launch consumes
these files. Each snapshot is limited to 32 MiB and restores up to 50
exchanges per open chat. Content may include commands, sensitive text
quoted by the model, draft questions and project paths.

With `terminal.restore_session = true`, each chat follows its original
split. If that pane could not reopen, its chat goes to the initial pane
with automatic execution disabled. With session restore off, chats open
on the initial pane. Check the connection before sending a request. The session
ID and pinned profile of a project chat survive a restart. No live PTY,
approval, queued action or screen grant is restored. Review unfinished
requests with **В черновик** or `/continue` and submit them manually.
A paused project plan takes precedence over queued drafts for `/continue`.

- In the Rook composer, press **Ctrl+R** (**⌃R** on macOS) or **↑** in an
  empty draft to search recent prompts in this chat and project session.
  Type to filter, use **↑/↓** or **Ctrl+R** to move, then **Enter** or
  click to replace the draft for editing. **Esc** keeps your draft.
  This never submits a request or restores attachments. In the terminal,
  Ctrl+R still goes to the shell.
- `/find TEXT` searches up to 50 matches in open chats locally. Click a
  result to navigate to its chat and exchange. Matches in terminal output
  open the recorded excerpt with the search term highlighted.
- `/fork` opens a separate terminal conversation with the same PTY and
  policy. `/fork 3` copies through exchange 3. Screen access, pending
  actions and approvals stay with the original. Forking does not rewind
  shell state or change files.

### Persistent interactive SSH tabs

For a shell that survives closing the window, install tmux on the server
and configure a dedicated rterm profile. Use the existing `[terminal]`
section to enable automatic reconnection on startup if desired.

```toml
[terminal]
restore_session = true

[[profiles]]
name = "ops"
program = "ssh"
args = ["deploy@server"]
ssh_tmux = "work"
```

Open **New tab with profile: ops** in Ctrl+Shift+P or start
`rterm --profile ops`. This opens or joins the same remote session every
time. Use distinct names for independent terminals. A session name takes
1–64 ASCII letters, digits, underscores or hyphens and cannot start with a
hyphen. Use one host argument or `["-p", "2222", "deploy@server"]`.
Configure keys, jump hosts and other options in your SSH client config.

- Closing a tab leaves the remote shell, programs and unsaved editor buffers
  running on the server. A server reboot or termination of the remote tmux
  server loses that state. Exit the last remote shell to end the session.
- A disconnected tab shows **Offline**. Right-click its title and choose
  **Reconnect SSH**, or select **Reconnect SSH (tmux)** in the palette.
  Reconnect and startup restore only attach to an existing session. Open
  the profile manually to create a new one.
- With `terminal.restore_session = true`, a clean exit saves tab names,
  nested split orientations and ratios, focus, zoom and working directories.
  On macOS and Linux, rterm can query the shell directory without OSC 7.
  Each managed SSH pane reconnects only if the profile name, program,
  arguments and tmux name still match. SSH authenticates again. A removed
  profile is skipped and its sibling takes the available space. Other panes
  start fresh shells. Ordinary SSH commands are never replayed.
- Startup opens at most 256 panes across all saved tabs. If a split layout
  is invalid or exceeds the remaining budget, only the saved focused pane
  is requested. Older single-pane sessions are still readable.
- rterm uses a separate tmux socket named `rterm-work` for the example
  above and starts the server with `-f /dev/null`. Use a recent tmux
  (tested with 3.7c). The bottom bar identifies the inner pane, program
  and screen mode. Rook reads the active inner rectangle and reports
  cursor positions relative to it. Chat context follows the pane ID.
  Use `@screen` in place of `@last`. Explicit `@selection` can include
  adjacent panes. Switching rterm tabs keeps tasks running.
- Inside managed tmux, press **Ctrl+B**, then **o** to work in another
  split. The sidebar follows the active pane. Each split keeps its own
  terminal chats, drafts and screen permissions. Select a chat marked
  **%N** to review its history without moving the terminal. Click
  **Перейти в tmux %N** to return to its pane, even in another tmux
  window. This uses a separate SSH connection and does not request
  screen contents or send your draft. rterm waits for the main terminal
  to show the target before allowing new requests. If the SSH connection
  is unavailable, switch manually. Project chats stay independent.
  A running command continues. With screen access for the task,
  Rook can check results and continue authorized automatic actions in
  the original split. The status strip shows its tmux pane ID. Normal
  typing or streaming logs in the other split do not cancel the task.
- Background control uses a second SSH connection to the same configured
  host. It requires noninteractive authentication and a known host key.
  The connection runs a temporary POSIX shell loop using tmux commands.
  It installs no files. Both connections must reach the same tmux server.
  If background reading fails, Rook waits for the original pane to become
  visible again within the task budget. Return there for manual approval.
- The background connection addresses a single pane by ID. Before sending
  input it checks the attachment marker, mode, cursor and visible contents
  again. Rook pauses on missing acknowledgment without replaying the input.
  Copy mode, a pending prefix, synchronized input or inconsistent geometry
  can interrupt a task. Other clients can still change terminal state
  between checks and delivery. A reconnect drops pending terminal input
  and screen permissions.
- In managed tmux, choose `/shell bash`, `/shell zsh` or `/shell sh`
  separately in each trusted shell. Review and run the fixed prompt change.
  It adds a visible `[rt:PID:status]` suffix until the shell exits. Bash
  needs promptvars and Zsh needs promptpercent. The outer terminal’s OSC
  markers do not identify their originating split. Without a matching
  prompt the exit code can remain unknown.

Run `python3 tests/rook_tmux.py` with the local SSH fixture image and
a debug build of Rook to exercise the background path. A test model opens
Vim and inserts Cyrillic text while another split streams logs. The test
checks both screens and rejects stale input after changes to the screen,
attachment marker or synchronized-input setting.

Run `python3 tests/ssh_tmux.py` from the repository root with the
`rook-ssh-fixture:20261014` Docker image. The test installs tmux, Vim, Bash and Zsh
inside a temporary container using Alpine packages, checks both split
orientations and synchronized input, disconnects in insert
mode, reattaches, saves the buffer and checks behavior after the shell exits.
It also verifies the exit code after switching away and back with continuous
output in the other pane in ash, Bash and Zsh.

### Temporary browser access to a project chat

Start or resume a local or SSH project session, then choose **+ → Открыть в браузере**
or type `/remote`. Choose **Только просмотр** to follow the conversation or
**Разрешить чат** to also submit prompts. Click **Открыть** on this computer,
or **Копировать ссылку** for a second device. The link expires in 30 minutes.
Keep rterm running. Click **Отключить** to revoke access immediately.
Closing the chat, loading a session or rewinding also closes the link.
Revocation leaves work already accepted by Rook running.

The server listens on a random port on `127.0.0.1` only. To connect from a
second device, use an SSH client with local port forwarding to the computer
running rterm. For example, if the link uses port 49152, run this on the
second device and open the complete copied link there.

```sh
ssh -N -L 127.0.0.1:49152:127.0.0.1:49152 user@computer-running-rterm
```

Use the same port on both ends. On a phone, configure the same local forward
in your SSH client and keep the tunnel active. Treat the full link as a
credential. Its fragment contains the session key. The browser removes it
from the address bar on load. Reopen the original link after a reload.
Keep the link private and avoid pasting it into a chat or recording it.

The page shows up to five recent exchanges plus the current prompt and reply,
the last twelve tool titles and up to sixteen agent statuses. These can contain
sensitive data. The page has no terminal input, screen or approval controls.
When the project is idle, chat links accept a plain prompt up to 8 KiB. Only
the browser's own active request can be stopped there. Browser prompts use
Read only when selected in rterm, otherwise at most Assist. A permission
request waits for your decision in rterm. The local draft stays on the desktop.
After a connection failure, check the chat before resending a prompt.

`python3 tests/rook_browser.py` runs the browser tests with Node, headless
Chrome (set `CHROME` to override the executable), a scripted model and the
isolated local SSH fixture.

### SSH project sessions

Use **+ → /ssh** to pick a trusted Rook profile, or enter `/ssh lab`.
Add a profile to Rook's user config (usually `~/.rook/config.toml`):

```toml
[execution_environment.profiles.lab]
kind = "ssh"
host = "user@trusted-host"
remote_workspace = "/srv/project"
```

Project mode requires a Rook build with `rook acp --ssh-profiles` and
`--local-workspace`. Each SSH chat uses a separate connection from the
terminal. The profile supplies the host and root. Rook uses existing host
keys and batch authentication. It does not inherit a terminal login or read
its screen. The client must be Unix and the remote needs Python 3. Remote
commands also need Linux with pidfd and Python 3.9 or later.

Opening a profile selects Assist. Use `@file`, `@folder`, `/tasks`, `/new`
and `/resume` in the selected workspace. Use `/terminal` for direct control
of the terminal again. Local Git, model, event and rewind commands are
unavailable in SSH project mode. Changing the host, program or remote root
requires selecting the profile again and starts a separate session history.

### Background commands over SSH

In a chat opened with `/ssh lab`, explicitly ask Rook to run a command in
the background. **/jobs** shows this session's remote jobs. Open **Вывод**
for up to 16 KiB of captured output. Named secrets suppress partial logs
until completion. **Стоп** requires confirmation and is disabled in Read only.
Closing the chat or stopping the local daemon leaves the supervisor running
on the host until completion, explicit stop or the configured command timeout
(capped at one hour). A host reboot or server logout policy can end it earlier.

Use `/resume` in the same profile to reconnect. The monitor polls roughly
every two seconds and retries failed read requests after 1, 3 and 8 seconds.
It never resends a start or stop action. If the connection stays unavailable,
open `/jobs` again after fixing it. Check the original receipt before retrying
any operation whose result is unknown.

Each remote workspace allows one mutating command at a time so that its
before and after snapshots remain attributable. Use separate roots to run
independent builds. This applies to `ssh_workspace` commands with
`background=true`. Ordinary terminal tabs keep their own SSH connections.

Run `python3 tests/rook_ssh_jobs.py` with matching debug builds and the local
SSH test image to exercise daemon restart, transient failure, session
isolation, stopping, undo and a nonzero exit.

### Reviewing SSH changes

In an SSH project, open **/diff** to list operations recorded by the current
session. Expand an entry and choose **Проверить на сервере**. This compares
the current state with the recorded result. Small text edits show the
original patch. Command snapshots show up to 100 changed paths. The preview
stays in the panel. This check is also available in Read only.

To undo a verified operation, choose **Откатить…** and confirm. Rook checks
the result again and refuses to overwrite a conflict. For a command, this
restores the captured files and directories of the remote workspace.
Processes and external effects such as database writes are outside the
snapshot. Undo overlapping changes newest first. An interrupted or uncertain
operation may need inspection in Rook before more writes can proceed.
This workflow covers the profile's own SSH operations only. Ordinary shell
commands typed in a terminal tab have no project snapshots.

### Planning in local and SSH projects

Use **/background GOAL** in a local or SSH project to let rookd own one
agent turn. Wait for the launch receipt before closing rterm. The selected
policy applies and requests requiring interactive approval cannot proceed.
The agent uses project tools without access to the terminal pane. Open a
different session to work in parallel. In the original project, use
**/resume** to reopen the session and **/background** to follow the latest
run, stop it or reload its conversation. Stopping does not undo changes.
After a daemon crash, open the session marked **Проверить задачу** in
**/resume**. Review the saved results. **Продолжить в фоне** starts a
continuation in the same session using the recorded conversation. This
requires an admitted prompt, a matching last turn and no unresolved operations
in its execution receipts. Permissions are capped at the original and current
modes. If an operation is uncertain, inspect **/diff** and **/jobs** first.
No turn is replayed automatically.

For parallel work in a local or SSH project, enter **/team GOAL**.
For example, try `/team Review the parser and the renderer independently, then summarize the risks`.
The lead can create up to 32 tasks and specify earlier tasks as prerequisites.
A worker can claim an available task, release it or mark it complete.
When a worker stops, unfinished claims become available again. The board
shows worker numbers matching the agent controls. Counts reflect agent reports.
Check the recorded tool results before relying on them.

To keep work across requests, use **/team @name GOAL**. For example,
`/team @release Check the build and record any blockers`. Open **/teams** in
the same session to inspect saved tasks and handoff notes without a model
call. **Продолжить в чате** adds the board name to your draft. Edit and
send it when ready, or type `/team @release Continue the remaining checks`.
After a restart, open the project and **/resume** that session first.

To leave a team working after closing the app, use
`/background /team @release Check the parser and renderer in parallel`.
The **В фоне** button on a saved board prepares this prefix in the composer.
Wait for the launch receipt. Reopen the session with **/resume** to see
active claims and shared notes. Members can share up to 12 short findings
per board. The lead can retire obsolete notes. These notes are visible to
subsequent workers on that board and should never contain secrets.

Ask the lead to assign roles, for example
`/team @release Ask qa to test the parser and build to check packaging`.
Open **/teams** and expand **Исполнители** to see assignments and replies.
**Поручить · qa** prepares an editable draft addressed directly to qa.
You can also create a role with `/team @release :qa Check the parser`.
The worker gets the task, attachments and its own role history. Rook
dispatches it directly and returns the worker's answer with its name.
Select **В фоне** on the same board or enter
`/background /team @release :qa Check the parser` for a daemon-owned run.
After a daemon crash, review **/teams** and **/diff** before assigning
unfinished work again. Direct assignments have no automatic replay.
A board supports eight roles with one concurrent assignment each.
Rook passes up to four previous task and answer excerpts back to the same
role. Each assignment uses a new child session with current permissions.
Shared board notes remain visible to the team.

Named boards keep completed tasks, dependencies and the latest progress
note for each task. Workers run for one prompt. A later request gets new
workers and releases incomplete assignments. Unfinished actions may have
changed files already. Check their effects before repeating them.
Each session supports up to 16 named boards with 32 tasks each. Names accept
letters, digits, underscores and hyphens up to 48 UTF-8 bytes. Session
deletion removes these boards. Forks start with their own empty directory.
This feature requires Rook ACP `savedTeams`.

An unnamed board lasts for one prompt. After **/resume**, the last board snapshot
recorded by the lead is visible. Workers do not restart. A completed
delegation includes a snapshot automatically. For background workers, collect
their results or list the board before finishing to record late updates.
The model decides how to delegate within Rook's configured limits. Tasks do
not lock files. Use independent scopes to avoid conflicting edits. The
current permission policy still applies. Requires Rook ACP `teamTasks`.

In a local or SSH project, use **/todo GOAL** to start immediately with the
usual permission checks. Rook can update up to 32 steps (3800 bytes including
markers) for this request. The project header shows the count and first open
step. Expand the checklist above the tool calls to read the full list, including
after **/resume**. Checkmarks reflect the agent’s report. Inspect tool results
for verification. The status flags unfinished steps or a missing list.
This requires a Rook build advertising `turnChecklist`. The request leaves
the agent’s default checklist setting unchanged.

Enter **/plan GOAL**. The first turn uses Read only even when Free is selected.
Review the proposed steps or use **Изменить** to edit, add, remove or move
steps up. Choose **Готово** to finish editing. Check the target and policy,
then choose **Выполнить план**. Each step runs in the same project session
under the selected policy. The panel displays progress and the current tool
requests. Drafting a message leaves the task running. Send it after the plan.

Rook must report verification for each step. An error, failed tool, open
question or missing completion report stops automatic advancement. The
agent's report is a model assessment. Inspect the results for important
changes. Stopping offers unfinished steps for review. The current step
might already have changed files.

With chat restoration enabled, rterm also saves the goal, completed steps
and remaining steps before dispatch in an unencrypted `plan-SESSION.json`
file in the chat directory. Plan text can contain sensitive data. A clean
restart restores the paused plan with its chat. After a crash, open the same
project or SSH profile and use `/resume SESSION`. The session, directory and
pinned SSH profile must match. Completing or dismissing the plan removes its
checkpoint. Dismissing does not undo changes.

Use `/continue` to review remaining steps. If a step was in flight, this
starts a read-only audit even in Free. Review the evidence, then choose
**Оставить шаг** to keep it or **Уже выполнен** to skip it. Edit and approve
the remaining steps before execution. No step is automatically retried on
restart.

### Recovering ordinary project requests

Enable `terminal.restore_rook_chats` to cover ordinary local and SSH project
prompts, including a queued prompt when its turn starts. Before sending the
prompt to Rook, rterm writes an unencrypted `request-SESSION-TIME.json`
file in the chat directory. It contains the goal, workspace identity,
attachment count and whether the request was read-only. Attachment bytes,
permissions and tool results are excluded. Receiving the completed reply
removes that request's file. Errors leave a checkpoint for review. Unsent
follow-ups become drafts on failure. Explicit cancellation clears the queue.

After a crash, reopen the same project or pinned SSH profile. Run `/resume`
and look for **На проверку**. Matching entries on the returned page appear
first. A checkpoint means the outcome needs checking and may also indicate
work still running in another window. Open the session and use `/continue`
for a read-only audit, including in Free. Review the evidence. **В черновик**
moves the goal into an empty composer and removes the checkpoint. Reattach
any required files, edit the request and send it manually. **Закрыть…**
removes the checkpoint without undoing changes. If there are multiple
checkpoints, reopen the session to review the next one. Project plans take
priority. Ordinary PTY commands have no project session to recover.

Run `python3 tests/rook_request_recovery.py` with the SSH fixture below to
exercise a lost reply on the very first turn, session discovery, blocked
writes during audit, draft preservation and cleanup locally and over SSH.

Run `python3 tests/rook_plan.py` with both debug builds and the local Docker
image `rook-ssh-fixture:20261014`. The test uses an ephemeral OpenSSH endpoint
on loopback and a scripted model for planning, edits, verification, conflict
detection and undo. Run `python3 tests/rook_recovery.py` with the same setup
to test a lost reply after a file write, read-only inspection and resumption
in another process, both locally and over SSH.

### Local project sessions

![Example project conversation with sample data](docs/rook-project.png)

Enter `/project /absolute/path` or use **+ → /project** to work locally.
The path remains visible. This mode uses **rook acp --shared** with a separate
connection per turn. Rook owns the durable session, tools, MCP configuration,
delegation, checkpoints and policy. Tools operate on the computer running
rterm even if the terminal displays a remote SSH session. No terminal
snapshot is attached to project prompts. Use `/terminal` to return to the
active pane. Entering either mode resets the policy to Assist.

Attach **local** files in either project mode by dragging them onto the
Rook panel or entering `/attach /absolute/path`. Use **+ → Снимок из буфера**
to preview a clipboard image. Remove any item with ×. Attachments are
snapshots sent with the next ordinary message, including queued messages.
Commands such as `/memory` do not send them. The limit is four attachments
per message, 256 KiB of UTF-8 text in total, and 2 MiB per PNG, JPEG, GIF
or WebP image (up to 4096 pixels per side). Use a vision-capable model.
Rook can retain submitted content in session history. rterm does not save
attachment bytes with its draft cache. Reattach files after restarting.

When Rook delegates work, expand an agent in **Агенты** to inspect its task,
tool calls, context usage and latest reply. The number before the arrow
identifies the parent. Approval requests display the requesting agent.
Choose **Уточнить** to send a message only to the selected delegate.
Queued means the message is waiting for its next step. A receipt means it
entered the delegate’s context, not that the work is finished. Messages
do not grant tool permissions. Older Rook versions omit this control.

Use **Стоп** on an agent or its row in **Задачи** to cancel that delegation
without switching chats. Stopping a chat cancels the entire turn. A stop
cannot undo changes or guarantee that external processes have terminated.
Only delegates advertising individual cancellation have this control.
`/resume` restores bounded final replies and known completion states.
Upgrade both `rook` and `rookd` for selective cancellation and result replay.

Replies stream into the panel. Tool status, context usage, permission
requests and edit previews appear in the conversation. Approvals apply
once. Enter queues up to eight follow-ups while a project task runs.
Use ↑ and ↓ to reorder them and × to remove one. **Пауза** holds the
next request while the current one keeps running. **Править** also
pauses the queue. In this editor Enter saves, Shift+Enter inserts a line
break and Esc discards the edit. The main draft stays separate. Click
**Продолжить** when ready to dispatch in the new order. Each request
keeps its attachment snapshots and cannot exceed its original access
mode or the current mode. Hover over the text to see its mode and files.
After a restart, unsent requests are inert drafts and need fresh attachments.
Run `python3 tests/rook_queue.py` to exercise this across ACP turns.

For a correction to the running project request, use **Уточнить** (↳ in a
narrow panel) or **Alt+Enter** (**⌥ Enter** on macOS). Only the main agent
receives this text at its next step. This does not interrupt a tool, grant
permission, or change the current policy. Attachments and slash commands
stay separate. One correction can wait at a time (4096 UTF-8 bytes, 32 per
turn). The control requires a matching Rook build and an ordinary project
prompt. Acknowledged corrections appear with the original question.
If the task ends before acknowledgment, check **Незавершённые запросы**
before resending. The agent may have seen the text even if the receipt
was lost.

In the main editor, Esc stops the task and clears its pending queue. A collapsed panel keeps
working within the running application. The Rook label shows **…** while
busy, **!** for a pending decision and **•** for a new background reply.

Open **Задачи** or enter `/agents` for a live overview of open chats.
Filter by activity, pending decisions, unread replies or problems. Each
card shows the target, request, tool activity, queue and available plan
progress. Expand a delegate's result for a preview (up to 400 characters).
Bars compare locally observed execution times within a chat. Restored
agents have no measured duration. Open a chat to read the full reply or
select a process under **Процессы** to inspect its output. Browsing the
overview keeps unread markers. Esc returns to the chat without stopping it.

Confirm **Стоп** on a chat to cancel its request and clear its queue.
A command already sent to a PTY can continue. Closing the original terminal
pane leaves independent project chats accessible while the application stays open.

Install matching `rook` and `rookd` binaries together. The first project
request starts a local daemon if needed. The daemon owns the shared store.
Each project chat has its own ACP connection, and concurrent prompts to
one session are rejected. Set `parallel = 2` in the relevant Rook model or
source configuration if your inference server can handle two requests at
once. Without a daemon binary or a running daemon, standalone mode still
requires exclusive store access. Use `rook daemon status` to check the
daemon and `rook daemon stop` after finishing all work.

| Command | Effect |
| --- | --- |
| `/help`, `/context`, `/permissions` | Show controls, current target and policy |
| `/new`, `/clear` | Clear the window transcript and detach the session without deleting Rook records |
| `/compact` | Summarize the saved project session with the configured model. In terminal chats only, keep six recent exchanges in the window. |
| `/context` | Inspect estimated project token usage, compaction threshold and count. Expand the summary after compaction or resume. |
| `/memory [query]`, `/remember text`, `/forget ID` | Search up to 50 project notes, add a note (4096 bytes max) or remove it by ID. Local directories and SSH profiles have separate scopes. Read only disables edits. Rook controls automatic recall. |
| `/resume`, `/resume ?query`, `/resume ID` | Browse project sessions, search titles and IDs, or open a session directly |
| `/background [GOAL]` | Start or monitor the latest daemon-owned agent turn |
| `/jobs` | Monitor background commands in this local or SSH project session |
| `/tasks` | Show the current tool activity list |
| `/agents` | Browse open chats, delegated tasks and background processes |
| `/cost` | Read a session usage snapshot during a local or SSH turn. Refresh with **Обновить**. |
| `/btw QUESTION` | Ask a separate question about the current project session during a turn. Esc dismisses the side card before stopping the main turn. |
| `/effort`, `/effort high` | Select low, medium, high, xhigh or max reasoning effort per project session. Provider support varies. |
| `/model`, `/model NAME` | Choose a configured model for this local or SSH chat. The project toolbar shows the selected alias. Listing creates no session. Selecting before the first prompt creates a session. The choice survives /resume and /new starts with the default. |
| `/remote` | Choose temporary browser access to this project session. |
| `/teams`, `/team @name GOAL` | Browse, create or continue saved boards for this session. |
| `/team GOAL` | Coordinate parallel agents in a local or SSH project on a shared board. |
| `/todo GOAL` | Start a local or SSH project task with a live checklist under the current policy. |
| `/plan GOAL` | Review and edit a read-only proposal before running the approved steps. |
| `/diff` | Review local files or SSH operations. Revert a local file, a local hunk or a verified SSH operation. |
| `/skills [query]` | Search installed Rook skills and add a reference to the draft |
| `/mcp`, `/hooks` | Inspect user settings, change server enablement and hook timeouts |
| `/review [question]` | Review attached snapshots in read-only mode |
| `/git` | Inspect staged, unstaged and untracked files locally or over SSH |
| `/worktree [name]` | Browse local Git checkouts, open another project chat, create or reopen a branch |
| `/events` | Browse the local session timeline and choose a message to rewind |
| `/undo NUMBER` | Confirm a rewind to an event in a new branch. File changes may be overwritten. Shell side effects are outside checkpoint coverage. |
| `@file PATH`, `@folder PATH`, `@git` | Ask Rook to inspect project content with read-only tools |

### Finding a project session

Type `@file mai` or `@folder src` in a project chat to complete a relative
path. Inline mentions work in a sentence such as `Explain @main`. Use ↑/↓
and Enter, Tab or a click to insert a suggestion. Esc dismisses the list.
The chooser inserts a path only. It never submits the draft or attaches
file contents. An initial shorthand like `@main` expands to the read-only
`@file` or `@folder` command. Inline mentions keep the chat policy.

Names are cached for 30 seconds in the project tab. Local discovery respects
ignore files. SSH uses the selected profile's workspace and exclusion list.
Both skip hidden entries and symlinks. The list is bounded by the workspace
scan and response limits, with up to 64 matches for each fragment.

**+ → Расход сессии** shows recorded input and output tokens, cache
usage and response estimates grouped by purpose, including side questions.
The headline includes priced responses from captured delegated sessions.
Token counts refer to the current session. A fork includes inherited history.
Amounts use the rates recorded with each response. Missing usage or prices
leave gaps. Retry attempts overlap responses and have a separate subtotal.
Opening the card reads Rook's journal without sending a model request.

Use **+ → Спросить отдельно** or type `/btw` followed by a question in
an existing local or SSH project chat. The request uses the session history
and selected model without invoking tools, sending draft attachments, or
entering the follow-up queue. Rook logs the exchange and usage separately.
The next main prompt excludes that exchange. One side question per chat
can run at a time, with an 8192-byte input limit and a 180-second generation
timeout. Providers with limited concurrency may queue the model request.
Closing the card does not erase the session log.

Open **Сессии** or type `/resume` in a local or SSH project. Enter a
case-insensitive title fragment or part of a session ID and press Enter
to search. Use ↑ and ↓ to select, Enter to open and Esc to return to the
chat. The search field is separate from the message draft.
The arrows beside the page number browse older and newer results.

With a matching Rook server, discovery lists up to 64 sessions per page
in descending creation order. It excludes delegated children and shows
the model, time since last update and a short ID. Interrupted requests
are marked and promoted within their page. Up to 16 sparse pages are
checked automatically per navigation. Use the next arrow to keep looking
if a page is empty. Older servers use their own order and rterm filters
titles and IDs locally. Use `/find` to search messages in open chats.

### Answering Rook questions

In a local or SSH project chat, a Rook `ask` call can present up to four
questions. Pick one or several options when offered, or type a custom
answer. A typed answer replaces the selection. **Далее** moves to the
next question, **Назад** lets you revise an answer, and **Отправить** sends
the batch. Use Shift+Enter for a line break. The main draft stays separate.
The task list shows the pending question while you work in another tab.

**Пропустить** leaves a question unanswered. The form closes on cancellation
or timeout (`agent.decide_alone_after_secs`). Rook can continue within the
existing permissions. Replies are ordinary conversation data and may be
saved in tool history. Keep credentials out of these fields.
Older ACP clients retain the single-choice permission dialog fallback.
Run `python3 tests/rook_questions.py` with both debug builds and the SSH
fixture to test a complete round trip.

### Project tool activity

Expand **Действия** and select a call to inspect its title, elapsed time and
selectable plain-text output. Live failures open automatically. Delegated
agents have separate lists. The status line shows model steps, wait times
and completed subtask counts when the Rook ACP server supports
`toolPreviews`. Older servers still provide titles and statuses.

With matching builds, cards show saved exit status, timeouts, background
starts, search counts and MCP content counts where recorded. Resumed calls
use saved dispatch timings, which can include approval waits and hooks.

Expand a **Diff** call and choose **Показать правку** for the saved edit or
write preview. The local preview covers up to three files and 8 KiB per
file. It stays tied to that call even after a later edit or rollback.
**Загрузить правку по SSH** explicitly requests the remote snapshot for
the original project session. It needs a reachable server and a retained
receipt. Large or binary changes may lack a text preview. Search, copy
or press Esc to return to the draft. Use `/diff` to check the current files
and review possible rollbacks.

The last 50 exchanges in an open chat keep collapsible tool lists.
Use `/find` to search call titles and retained previews alongside messages.
Opening a saved result requires the matching workspace, SSH profile and
session. Window snapshots omit tool output. Use `/resume ID` to restore
the latest 50 requests from Rook and `/events` for older entries.
Repeated loads replace matching project turns in the chat.

A preview contains up to 4096 bytes of verified UTF-8 output, preserving
the beginning and end. Results above 1 MiB or the server history limit
are skipped. The panel retains output for the latest 256 main calls per request and
tracks up to 128 calls per child. Review output before copying it, as it
may contain private project data. Loading a session restores measured main
call results without inventing timings. Child history retains summaries.

Choose **Открыть полный вывод** on a result to inspect the text saved by
Rook. A separate read-only connection checks the project, session,
delegation chain, event and object hash. It never reruns a command.
The viewer accepts UTF-8 results up to 16 MiB or the server history
limit, whichever is smaller. Tools may already have shortened their
output before saving it. The viewer removes control characters other
than tabs and line feeds. Search covers all pages. Enter and Shift+Enter
cycle through exact matches, and Esc returns to the existing draft.
Closing the viewer cancels only the read.

### Project extensions

Open a local project, then use **+** or enter a command. These panels
require the Rook CLI on the local machine. They do not operate on a remote
profile or change the embedded terminal screen tools.

- **/skills** lists project skills with versions, sources, estimated costs
  in tokens and availability. Filter by name or description with
  `/skills query`. **Открыть** shows the resolved instructions as plain text.
  **В черновик** adds a request to use `load_skill` by name. Review the
  draft and send it manually. The model decides whether to call the tool.
- **/mcp** lists servers in your personal Rook configuration. Enable or
  disable one after confirmation. **Подключения rookd** inspects daemon
  connections for this directory and can reconnect one server. This can
  start programs or contact external servers. Project ACP connections
  have a separate lifecycle.
- **/hooks** shows each hook's position, event, filter presence, UI flags
  and timeout. Select a timeout and confirm to update that entry.

The settings panels use `rook config extensions` and require a matching
Rook build. These edits affect all projects using the same user config
when settings reload. An already running service may retain old settings.
Review the configuration before enabling a server. Read only disables
writes and connection checks. Refresh the list after concurrent file edits.
Run `python3 tests/rook_extensions.py` with the debug builds to test an
isolated configuration, a local skill and a disposable stdio server.

### Git review

Click **Git** in a local or SSH project or enter `/git`. This opens a read-only
snapshot of the project directory, including edits made outside Rook.
The first status column is the index and the second is the working tree.
Select a file to compare both versions separately. Renames appear as
deletion and addition. Untracked files (`??`) have a text preview up to
256 KiB. Each Git command accepts up to 1 MiB of UTF-8 output.
Use **Обновить** for fresh results. Opening Git does not send files to
the model or interrupt an agent. For session-specific rollback and SSH
operations, use `/diff`.

Choose **На ревью** beside a Git section or an individual `@@` header
to attach its current contents to the draft. The draft keeps your question
and adds `/review`. Click a text attachment to check the exact snapshot,
or use × to remove it. Enter submits all attached files, including any
already in the draft. The current conversation remains in context.
The request uses read-only mode even in Free and can wait in the queue.
Without attachments, `/review` opens Git for selection. Lines shortened
in the viewer cannot be attached from Git. Up to four attachments and
256 KiB of text fit in a prompt. Test with `python3 tests/rook_attachments.py`.

In an SSH project the matching Rook build uses an independent ACP connection
bound to the configured SSH profile. No terminal input or model request is
needed. The remote workspace must be a Git checkout root with a real
`.git` directory and Git on the system PATH (/usr/bin or /bin). Linked
worktrees, external filters, config includes and submodule changes are
unsupported in this view. The SSH worker enforces its configured file,
entry and output limits. After a failed preview you can choose another
file from the last successful list. Run `python3 tests/rook_ssh_git.py`
against the local OpenSSH fixture to exercise this path. This test installs
Git inside the disposable Alpine container if needed.

### Parallel project chats with Git worktrees

Open the root of a trusted local Git repository with `/project`. Choose
**+ → /worktree** or type `/worktree fix-logs`. Git must support
`git worktree list --porcelain -z`. Enter a short name using letters
(A–Z, a–z), digits, underscores and hyphens, starting with a letter or digit.
Confirm the branch and destination. For a main checkout named `app`,
`fix-logs` creates the sibling `app.rterm-fix-logs` on `rterm/fix-logs`.
New branches start at the displayed commit. Uncommitted changes stay in
the original directory. Existing branches under `rterm/` can be checked
out again from **Сохранённые ветки**.

Choose **Новый чат** on the desired checkout. This opens a fresh project
session in a separate Rook tab. The original conversation, draft and
terminal stay in place. The new chat starts in Assist or inherits Read only.
Set the model's parallel capacity to at least two for concurrent inference.
Git worktrees share repository metadata. Git hooks and filters may run.
A checkout provides file separation, with no additional security sandbox.

**Изменения** displays status, untracked names and a tracked diff from the
common ancestor with the current checkout. Git output is limited to 1 MiB
per invocation. Refresh after changing branches or committing.
**Убрать…** removes a clean sibling checkout following the naming convention
above, keeping its branch. Close its chats and stop jobs first, including
those in other windows. Dirty, ignored or untracked files prevent removal.
Read only disables creation and removal. Closing a chat never removes files.
There is no automatic commit or merge.

Run `python3 tests/rook_worktrees.py` with the debug builds to exercise two
concurrent sessions, file isolation, inspection, removal and reopening
in a disposable repository using a loopback model.

### Project timeline

Open **/events** in a local or SSH project session. Choose **Раньше** or **Позже**
to navigate, or jump with `/events from N` and `/events before N`. When
tools occupy the latest page, rterm looks back up to four pages for a prompt.
**Подробно** shows expandable replies, tool calls, results and checkpoints.
The timeline uses durable Rook event numbers, including after `/resume`.

Tool results include call status and duration when the recording provides
them. This measures the tool call. A background command may still be running.

In SSH projects, **Изменения SSH** opens the current session’s **/diff**.
**История SSH** takes you back to the timeline. History and conversation
branches require an updated Rook with ACP project actions `history` and
`branch_before`. The current SSH profile and workspace must match the session.
SSH file restoration also requires `native_rewind_preview` and `native_rewind`.
Switching the access mode clears a pending confirmation. Open **/events**
again to choose a new point.

Choose **Вернуться до сообщения…** on a prompt. The selected message and
everything after it are excluded from a new conversation branch.

- **Только диалог** opens the branch with files unchanged.
- **Только файлы** restores checkpointed files and keeps the current conversation.
  In local projects Rook also records a recovery branch and displays its ID.
- **Диалог и файлы** opens the branch and restores checkpointed files.

Review the folder and confirm. Read only disables all three actions.
Finish pending plans and background work first. The original conversation
remains accessible via `/resume ID`. Branches share the working directory.
Local restoration can overwrite manual edits and remove created files.
For individual previews and conflict checks use `/diff`. The terminal scrollback
and PTY are unchanged.

#### SSH file restoration

Select **Проверить на сервере**. Expand each entry to review the recorded
patch or list of paths when available. Choose **Восстановить на сервере**
to confirm. Rook checks the original project, session, event numbers and
receipt list again. A new turn invalidates the preview. Conflicting files
block the restore. Older operations on the same path or workspace can
depend on newer ones and require another check during restoration.

Each operation is journaled separately, newest first. An interruption
or late conflict can leave a partial restore. Open `/diff` in the original
session before sending another prompt. The recovery card lists confirmed
operations and missing acknowledgements. Choose **Проверить и продолжить…**
to reconcile the recorded operations with the server, including after a
daemon restart. Review the remaining steps and confirm again. If the last
reply was lost, **Завершить восстановление** can finish the branch without
repeating the writes. Confirmed operations describe past changes. They
do not certify the current contents of files edited since the interruption.

A new turn invalidates the recovery shortcut. If a remote checkpoint
itself remains in an uncertain phase, inspect it manually via `/diff`.
Branches keep their own receipts.
Only recorded changes from this session’s `ssh_workspace` calls can be
restored. Use `/diff` for older receipts without event numbers. Commands
typed into a terminal, files outside the snapshot and external effects
such as database writes are outside this operation.

Run `python3 tests/rook_ssh_rewind.py` with the same Docker fixture as
`tests/rook_ssh_jobs.py` to exercise conflicting edits, stale previews,
multiple writes to one path, command snapshots, lost SSH replies, daemon
restart and branching.

### Background commands in a local project

Open a local project with `/project /absolute/path` and ask Rook to run a
command in the background. When Rook uses `run_command` with `background=true`,
open `/jobs` to see the processes, time since output and exit codes. Select
a process to inspect or copy up to 16 KiB of recent output. Treat the log
as private. Stopping an individual process requires confirmation and is
disabled in Read only.

With matching builds and a running `rookd`, closing a chat leaves these jobs
running. Use `/resume` and then `/jobs` in the same project to reconnect.
The optional `terminal.restore_rook_chats` setting remembers whether to
reconnect the monitor. It does not save process logs or pending stop requests.
Stopping the daemon ends live jobs. Check recovery for unconfirmed exits.
Commands typed directly into a terminal pane are outside this monitor.

Run `python3 tests/rook_jobs.py` with both projects built in debug mode to
exercise reconnect, isolation, stopping one process and exit recovery.

### Reviewing local changes

With matching builds of rterm, rook and rookd, open **/diff** and expand a
file. **Принять** keeps the version already on disk as the new baseline.
**Отклонить…** restores a modified or deleted file, or removes a created
file after confirmation. For multiple separate hunks, **Отклонить фрагмент…**
restores only the selected lines. Remaining changes stay open for review.
These decisions leave the Git index untouched.

Only verified local file-tool edits with a text preview are actionable.
Read-only mode disables decisions. If another editor changes the file or
its permissions, refresh **/diff** and resolve the conflict manually.
Older checkpoints and shell writes lack verified versions. Preview limits
are 256 KiB per file version and 512 KiB of combined diff text.
Run `python3 tests/rook_review.py` with both debug builds to exercise
the workflow against a local test model.

## Building

With sibling `rterm` and `rook` checkouts on macOS or Linux, run `./run-with-rook.sh` to build both locally. Rook uses its own model configuration.

```bash
cargo build --workspace                 # full workspace
cargo run -p rterm-app                  # GUI (needs a display)
cargo run -p rterm-app --release        # optimized GUI
cargo run -p rterm-app -- --smoke       # headless PTY + parser pipeline
cargo test --workspace                  # 400+ unit tests
cargo clippy --workspace --all-targets -- -D warnings
```

Default-feature build pulls in winit / wgpu / glyphon / cosmic-text / mlua
(LuaJIT vendored). Cold release build is ~1 min on a typical laptop.

## CLI

```
rterm [OPTIONS]
  --config <path>                     Load this config instead of the default
  --smoke [--json]                    Headless PTY+parser sanity run
  --render-test                       Open a window, present one clear-only frame
  --list-actions [prefix] [--labels|--json]
  --list-events  [prefix] [--json]
  --list-keybindings [substr] [--json]
  --list-fonts   [substr] [--json]
  --print-config                      Resolved config as TOML
  --print-default-config              Bundled default.toml template
  --print-paths [--json]              Config / plugins / cache paths
  --check                             Validate config + lua, exit non-zero on error
  --font-size <pt>                    Override font size for this run
  --font-family <s>                   Override font family for this run
  --version [--json]
  --help
```

## Configuration

Two surfaces, both at `~/.config/rterm/` (`%APPDATA%\rterm\` on Windows):

- **`config.toml`** — declarative settings. Run `rterm --print-default-config
  > ~/.config/rterm/config.toml` to seed a fully-commented template.
- **`init.lua`** + **`plugins/*.lua`** — imperative behaviour, event hooks,
  custom actions.

Both surfaces hot-reload — edit the file and changes apply on save without
restarting rterm.

See [docs/README.md](docs/README.md) for the documentation index —
configuration schema, keybindings, themes, UI tour, and the Lua plugin
API are split across focused files.

## macOS shortcuts

| Keys | Action |
|---|---|
| ⌘T / ⌘W / ⌘⇧W | Open tab / close pane (tab if unsplit) / close entire tab |
| ⌘1…9 | Select terminal tab by position |
| ⌘⇧[ / ⌘⇧] or ⌘⌥← / ⌘⌥→ | Previous / next tab |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| ⌘D / ⌘⇧D | Split side by side / stack panes |
| ⌘[ / ⌘] | Previous / next pane |
| ⌘⇧I / ⌘⇧Enter | Rename tab / toggle focused pane zoom |
| ⌘A / ⌘C / ⌘V or ⌘⇧V | Select whole terminal history / copy / paste text |
| ⌘Z | Undo a command-line edit (Ctrl+_) |
| ⌘← / ⌘→ / ⌘⌫ | Beginning / end of command line / erase to beginning |
| ⌥← / ⌥→ / ⌥⌫ | Previous word / next word / erase previous word |
| ⌘⌦ / ⌥⌦ | Erase to line end / erase next word (⌦ is Fn+Delete on MacBooks) |
| ⌘↑ / ⌘↓ / ⌘K | Top of history / bottom / clear scrollback |
| ⌘F / ⌘G / ⌘⇧G | Find / next match / previous match |
| ⌘E | Find the first nonblank line of selected terminal text literally |
| ⌘⇧↑ / ⌘⇧↓ | Previous / next shell prompt with shell integration |
| ⌥⌫ / ⌘⌫ in search or the palette | Delete previous word / clear query |
| ⌘+ / ⌘− / ⌘0 | Increase / decrease / reset font size |
| ⌘, / ⌘⇧P / ⌘⇧A | Settings / command palette / toggle Rook |
| ⌘⇧/ | Toggle shortcut help |
| ⌃⌘F | Toggle native fullscreen |
| ⌘H / ⌘⌥H | Hide rterm / hide other applications |
| ⌘M / ⌘Q | Minimize / quit |

Command-line editing uses Readline-compatible keys. Alternate screens and
enhanced Kitty keyboard mode keep their own Option navigation. Ctrl+C
still interrupts the foreground process. The Rook editor handles its own
text editing and clipboard shortcuts. Terminal shortcuts use physical
key positions, including when typing with a Russian input source.

## Default keybindings

| Combo                       | Action                                    |
|-----------------------------|-------------------------------------------|
| `Ctrl+Shift+T` / `W`        | New / close tab                           |
| `Ctrl+Shift+←` / `→`        | Switch tab                                |
| `Ctrl+Shift+Tab`            | Switch to last tab                        |
| `Ctrl+Shift+,` / `.`        | Move tab left / right                     |
| `Ctrl+Shift+D` / `E`        | Split horizontal / vertical               |
| `Ctrl+Shift+X`              | Close pane                                |
| `Ctrl+Shift+Z`              | Zoom / unzoom focused pane                |
| `Ctrl+Shift+{` / `}`        | Swap pane with previous / next            |
| `Alt+←/↑/→/↓`               | Focus pane spatially                      |
| `Alt+1..9`                  | Focus pane N (DFS order)                  |
| `Alt+Shift+←/↑/→/↓`         | Resize focused pane                       |
| `Ctrl+Shift+V` / `Shift+Insert` | Paste                                 |
| `Ctrl+Shift+C` / `Ctrl+Ins` | Copy selection                            |
| `Ctrl+Shift+Y`              | Copy hovered URL                          |
| `Ctrl+Shift+F`              | Search scrollback                         |
| `Ctrl+Shift+P`              | Open command palette                      |
| `Ctrl+Shift+H`              | Toggle help overlay                       |
| `Ctrl+Shift+K`              | Clear scrollback                          |
| `Ctrl+Shift+=` / `-` / `0`  | Font size: bigger / smaller / reset       |
| `Shift+PgUp/PgDn`           | Scrollback page                           |
| `Shift+Home/End`            | Scrollback top / live                     |
| `Ctrl+Alt+↑/↓`              | Jump prev / next prompt (OSC 133)         |

User bindings live in `[[keybindings]]` blocks in `config.toml` and override
defaults. List every available action with `rterm --list-actions --labels`.

## Environment variables

- `RUST_LOG` — tracing filter. Try `RUST_LOG=rterm=info,wgpu_hal=warn`.
- `WGPU_BACKEND` — `vulkan|gl|metal|dx12|primary|secondary`. Auto-defaults to
  `gl` on WSL2.
- `WGPU_PRESENT_MODE` — `fifo|mailbox|immediate|autovsync|autonovsync`.
  Auto-defaults to `fifo` on WSL2.
- `WGPU_DEBUG=1` — enable wgpu validation + debug callbacks.
- `WAYLAND_DISPLAY` — unset → winit falls back to X11.
- `SHELL` — fallback shell when `[shell] program` is unset.
- `RTERM_CONFIG_PATH` — override the default config path (used by every
  sub-flag that resolves it).
- `RTERM_SMOKE_COMMAND` — replace `echo hello rterm` in `--smoke`.

## Architecture

```
crates/
├── rterm-core     VT/ANSI parser, cell grid, scrollback ring, alt-screen,
│                  scroll region, full SGR, cursor motion, erase, scroll,
│                  save/restore, DECSET/DECRST, OSC. Pure data; no I/O.
├── rterm-pty      Cross-platform PTY via portable-pty. Owner + clonable
│                  PtyControl for write/resize across threads.
├── rterm-config   TOML schema for config.toml; loader + hot-reload helpers.
├── rterm-plugin   Lua 5.4 plugin host (mlua, LuaJIT vendored). Event
│                  dispatch, snapshot-pushed Lua API surface, custom action
│                  registration.
├── rterm-render   winit + wgpu + glyphon. Tabs with BSP tree of horizontal
│                  and vertical split panes, background-quad pass, per-cell
│                  rich text, mouse reporting, bracketed paste, scrollback
│                  viewport, selection, clipboard, URL open, search overlay.
└── rterm-app      `rterm` binary. CLI parsing, config + plugin watcher,
                   bridges PluginHost ↔ App via the EventSink trait, runs
                   the renderer.
```

### Lock discipline

- Per-pane `Arc<Mutex<Terminal>>` — held briefly by the PTY reader thread
  per chunk and by the renderer per frame.
- `std::sync::Mutex` is NOT reentrant. Snapshot code that collects guards into
  a `Vec` must read all needed state through those guards (see
  `crates/rterm-render/src/lib.rs` around the `focus_syncing` read for an
  example).

## Roadmap

The live, prioritized work plan lives in [ROADMAP.md](ROADMAP.md). What
remains is the hard tail: font ligatures (glyph shaping), damage-tracking
render invalidation, and detach/attach over IPC. Items previously listed
here as future work have shipped — Kitty keyboard protocol, GIF animation,
Sixel graphics, profiles/SSH manager, per-context command history,
absolute-line selection, right-click context menu, and the tab-drag ghost
label.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. Unless you explicitly state
otherwise, any contribution intentionally submitted for inclusion in this
project by you shall be dual licensed as above, without any additional terms
or conditions.
