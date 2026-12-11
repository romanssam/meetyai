# meetyai

A Windows command-line tool for streaming Russian speech recognition with sherpa-onnx and the T-one model. It accepts an 8 kHz mono PCM16 WAV file or audio playing on a selected Windows output.

## Build

Use a Windows x64 MSVC Rust toolchain, Visual C++ Build Tools and the Windows SDK. From the repository root, run:

```powershell
cargo build --locked
cargo test --locked
```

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
