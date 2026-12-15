# meetyai

MeetyAI runs on your own hardware. It transcribes calls locally and uses your chosen AI agent to answer questions with context from Jira, pull requests, MCP tools, and your local vector knowledge base.

With local agents and sources, all meeting data stays on your machine. If you connect an external provider or service, your requests go directly to it. MeetyAI collects no user data, sends no telemetry, and never routes your traffic through its own servers.

## Desktop window on Windows

Run the desktop app from the repository root with Node.js 22.12 or later, the Rust x64 MSVC toolchain, a Windows SDK (including the resource compiler), and WebView2 installed. Use a developer shell with the compiler and SDK on its search path.

```powershell
npm ci
npm run desktop
```

The command opens the native MeetyAI window. Launching the executable again brings the existing window to the foreground and restores it if minimized. The current session stays open.

### Meetings and calendar

Choose **Новая встреча** and enter a name. **Открыть чат** creates an ordinary conversation without a date. **Начать встречу** records the actual start and opens the chat. Neither action starts audio capture. To start a meeting in an existing chat or give it a date, use its header or sidebar menu.

Open **Календарь** to view a day, week or month in the system time zone. Click a free slot, select an interval or choose **Создать**. The right panel lets you edit both dates and times, the color, group, call URL and preparation. Use the next date for an overnight meeting. Choose the UTC offset for a repeated local hour. Drag a card to move it or drag its lower edge in the day or week view to change its duration. You can also edit the times in the panel. If you close an edited form, choose whether to continue editing or discard your changes. Only saved meetings persist.

**Ближайшие встречи** opens the selected plan in its week. A plan appears in the sidebar and chat search when you start it. **Перейти на созвон** opens the saved web address separately in the system browser. **Незавершённые** lists all active meetings. Stop any capture before using **Завершить встречу**. Leaving the chat or stopping capture keeps the meeting active. Planned slots stay in the grid and actual times appear in the panel. An unplanned meeting uses its actual time until you assign a slot. **Убрать из расписания** moves a chat to **Без даты** and keeps its history. Open a past meeting to return to the chat or read any archived transcripts by session and audio source.

**Повестка** accepts optional plain text. **Вставить заготовку** appends a template. **Связать с чатом** lets you combine your own preparation with permitted excerpts from one earlier chat. The link is one-way. **Снять связь** withdraws access to the linked conversation and dependent answers. **Автопоиск** searches available project sources. Choosing a collection limits search to its saved sources. A collection or group never grants access to another chat. Add material URLs one per line. The calendar does not fetch them. The call URL stays local and is excluded from the agent's context.

Use **Ctrl+K** to find a meeting, **Ctrl+Shift+L** to toggle the meeting list and **Ctrl+Shift+N** to toggle notes. The chat displays Markdown in questions and answers. **Enter** sends the question. **Shift+Enter** inserts a line break. When a reply uses linked material, the chain button controls whether the next question continues it. Click **Копировать** under a completed reply to copy the original Markdown. Open a numbered citation or expand **Источники** to inspect the source. **Ход работы** shows the agent's steps separately.

Groups in the sidebar can be renamed, collapsed and removed. Removing a group keeps its meetings. **Удалить чат** stops the selected session, removes its local chat data and schedules cleanup of verified recording files. The app keeps files it cannot verify and reports incomplete cleanup. Use **Повторить очистку** to retry pending files. The local database is `%LOCALAPPDATA%\meetyai\knowledge\accountingsystemfrontend\knowledge.sqlite3`. On first upgrade from schema versions 1–5 the app saves a SQLite backup named `knowledge-before-v6-*.sqlite3` beside the database. Keep that copy private. Existing chats with unknown times are available in **Без даты**. Older MCP replies without verifiable connection identities are hidden.

Open **Настройки** at the bottom of the sidebar. Changes apply after **Сохранить**. The settings are local to this workspace.

- **Codex** checks the installed App Server, sign-in state, models and reasoning levels. Choose a model and a supported level, or keep automatic selection. A public summary appears in **Ход работы** only when provided. The app uses a fresh ephemeral thread per request. It sends the question, authorized context, relevant excerpts and limited history to the agent. The local `search_knowledge` step queries the authorized collection before generation. Additional searches can be requested by Codex.
- **Агенты** connects an installed Claude Code executable or a compatible Windows executable that accepts UTF-8 through standard input and returns plain text through standard output. Check the path, arguments and test response before selecting the agent. Claude Code requires non-interactive mode with tools and session persistence disabled. External model choice and data retention depend on the provider. A successful test cannot prove process isolation.
- **MCP-серверы** lists configured Codex servers and supports local standard I/O and remote HTTPS connections. Check the connection, enable it and select individual read tools. Only simple object schemas with scalar fields are supported. Use the selector next to the question for a manual call. Re-enter arguments on retry. The special automatic `project_handbook.handbook_project` publication check requires the configured Codex registration and access to `handbook/project`. Custom servers must be verified again after restart to restore dependent replies. Changing or disabling a connection invalidates previous access.
- **Звук** saves device, selection length, model directory and file preferences for the next capture. Changing settings never starts recording.

Only connect trusted programs and servers. Local executables run with the current user's permissions and may contact third parties. Tool annotations cannot guarantee read-only behavior. Never put credentials in addresses or arguments. Use the name of a dedicated `MEETYAI_MCP_` environment variable for a new integration. HTTPS uses its value as a bearer token. A local server receives the named variable. MeetyAI leaves the global Codex profile untouched.

For transcription, open **Расшифровка**. Select the headphones or speakers used by the call, then choose **Начать**. The microphone starts off. To include it, enable it and choose its input before starting. The local T-one model directory can be set in the window, through `MEETYAI_MODEL_DIR`, or by placing `model.onnx` and `tokens.txt` in a `model` folder next to the executable.

The transcript shows separate live hypotheses for system audio and microphone input. Pauses finish a line. **Ctrl+Alt+F10** opens or closes a manual interval. **Ctrl+Alt+F9** selects the previous 20 or 30 seconds of available audio. Both shortcuts are global during capture. Choose **В чат** to submit a selected excerpt as text and retain its time range. Stop leaves the transcript readable. Starting another session or closing the window clears it. Audio and full transcripts stay in memory by default. Enable either archive option before capture to save WAV or text files under `%LOCALAPPDATA%\meetyai\recordings`.

For a standalone build, run `npm run desktop:build`. Open `target/release/meetyai-desktop.exe` with the sherpa-onnx and ONNX Runtime DLLs from the build beside it. The desktop capture continues until stopped. The time limit documented below applies to the CLI.

### Test without recording audio

Run `npm run test:ui` for the device-free browser checks (Microsoft Edge on Windows). To exercise the native window with local speech, use the dedicated WAV build. Both source lists in this build contain only test inputs. It reads the official 8 kHz mono PCM16 sample directly, repeats it with a pause, and never opens a physical audio stream.

```powershell
$env:MEETYAI_MODEL_DIR = Read-Host 'T-one model directory'
$env:MEETYAI_TEST_WAV = Join-Path $env:MEETYAI_MODEL_DIR '0.wav'
npm run build
cargo run --locked -p meetyai-desktop --features wav-fixture
```

## Build

Use a Windows x64 MSVC Rust toolchain, Visual C++ Build Tools and the Windows SDK. From the repository root, run:

```powershell
cargo build --locked
cargo test --locked
```

To test the 30-second audio history and manual selection without opening an audio device, run:

```powershell
cargo test --locked --lib --test ring
```

The tests feed numbered mono samples at 8 kHz. At 39 seconds, the 30-second
history contains samples `72000..312000`. A manual selection opened at 2 seconds
and finished at 39 seconds returns all 296,000 samples in `16000..312000`.
Both ranges exclude the upper bound. A gap between packets advances meeting
time without increasing the sample count.

In the Rust library, call `manual_key_down(at)` for each press and
`manual_key_up()` on release. A held key cannot finish or reopen a selection.
The second press returns the samples received so far within the marked window.
An empty window returns no result. `cancel_manual()` discards the open selection
and keeps the history. `pause()` clears both buffers but keeps the meeting
counter. `stop()` also resets the counter for a new meeting. The open selection
uses memory proportional to the number of samples it receives. The Windows `select` command uses the same ring for live capture.

## Run

Download the [streaming T-one model](https://k2-fsa.github.io/sherpa/onnx/pretrained_models/online-ctc/t-one-ctc-models.html) and extract it. Set `$model` to the directory containing `model.onnx` and `tokens.txt`.

```powershell
$model = Read-Host 'Model directory'
cargo run --locked -- $model (Join-Path $model '0.wav')
```

For WASAPI loopback, list the active outputs and copy the full ID of the output you intend to capture.

```powershell
cargo run --locked -- outputs
$id = Read-Host 'Output ID'
cargo run --locked -- loopback $model $id 10
```

The last argument sets the capture duration in seconds (1–60). Loopback includes every sound playing on that output. Isolate the output before starting. The tool does not open a microphone or save captured audio.

Type `stop` and press Enter to cancel without a final transcript. Closing standard input also cancels capture. If the output becomes unavailable, enter `retry <output-id>` to select it again or `quit` to exit.

### Select part of the Windows output

Use an isolated output on which everyone has agreed to capture audio. Loopback
includes other apps and any microphone monitoring routed to that output. The
app opens only the specified render endpoint. It keeps audio in RAM.

```powershell
cargo run --locked -- select $model $id 45 20
```

The example listens for up to 45 seconds and uses a 20-second lookback. The
capture limit is 1–60 seconds. Use `30` instead of `20` for a longer lookback.
Keep standard input open. After `ready`, either shortcut also works when
another window has focus.

| Action | Effect |
|---|---|
| Ctrl+Alt+F9 | Select the preceding 20 or 30 seconds of available audio. |
| Ctrl+Alt+F10 | Press once to start a manual interval. Release and press again to finish. |
| Type `cancel` and press Enter | Discard the open manual interval. The ring stays available. |
| Type `stop` and press Enter, or close standard input | Stop the session and suppress unfinished results. |
| After an output error, type `retry <output-id> [seconds]` | Start a fresh capture on the explicit output. The optional duration can shorten the next attempt. |

Each completed interval goes to its own local T-one stream. The terminal shows
its meeting-time boundaries, sample indices and recognized words. The end is
exclusive. Holding a shortcut produces one command. If either shortcut is
already registered, the app names the unavailable combination and exits before
capture. A lost output closes its capture and clears both audio buffers.
Unfinished manual intervals are discarded on timeout.

WASAPI timestamps and Windows hotkey message times are aligned to the
performance counter. Accuracy at the keyboard is limited by the Windows message
timestamp. A late packet can belong before a keypress. The selector waits until
both inputs cover the boundary. If Windows sends no packets, the result can
wait until the next packet or the capture deadline. No samples are invented
during the gap. Decoding runs on another thread. If two fragments are already
waiting for that thread, a further selection reports that the recognizer is busy.
