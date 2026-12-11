# meetyai

MeetyAI runs on your own hardware. It transcribes calls locally and uses your chosen AI agent to answer questions with context from Jira, pull requests, MCP tools, and your local vector knowledge base.

With local agents and sources, all meeting data stays on your machine. If you connect an external provider or service, your requests go directly to it. MeetyAI collects no user data, sends no telemetry, and never routes your traffic through its own servers.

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
uses memory proportional to the number of samples it receives. These commands
are not yet wired to live capture or Windows hotkeys.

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
