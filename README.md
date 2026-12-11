# meetyai

MeetyAI runs on your own hardware. It transcribes calls locally and uses your chosen AI agent to answer questions with context from Jira, pull requests, MCP tools, and your local vector knowledge base.

With local agents and sources, all meeting data stays on your machine. If you connect an external provider or service, your requests go directly to it. MeetyAI collects no user data, sends no telemetry, and never routes your traffic through its own servers.

## Desktop window on Windows

Run the desktop app from the repository root with Node.js 22.12 or later, the Rust x64 MSVC toolchain, a Windows SDK (including the resource compiler), and WebView2 installed. Use a developer shell with the compiler and SDK on its search path.

```powershell
npm ci
npm run desktop
```

The command opens the native MeetyAI window. Launching the executable again brings the existing window to the foreground and restores it if minimized. The current session stays open. Select the headphones or speakers used by the call, then choose **Начать**. The microphone starts off. To include it, enable it and choose its input before starting. The local T-one model directory can be set in the window, through `MEETYAI_MODEL_DIR`, or by placing `model.onnx` and `tokens.txt` in a `model` folder next to the executable.

The transcript shows separate live hypotheses for system audio and microphone input. Pauses finish a line. **Ctrl+Alt+F10** opens or closes a manual interval. **Ctrl+Alt+F9** selects the previous 20 or 30 seconds of available audio. Both shortcuts are global during capture. Selected text appears separately. Stop leaves the transcript readable. Starting another session or closing the window clears it. Audio and transcripts stay in memory.

For a standalone build, run `npm run desktop:build`. Open `target/release/meetyai-desktop.exe` with the sherpa-onnx and ONNX Runtime DLLs from the build beside it. The desktop capture continues until stopped. The time limit documented below applies to the CLI.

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
