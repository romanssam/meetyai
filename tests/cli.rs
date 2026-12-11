use std::process::Command;

#[cfg(windows)]
#[test]
fn loopback_requires_a_bounded_duration_before_opening_any_device() {
    let output = Command::new(env!("CARGO_BIN_EXE_meetyai"))
        .args(["loopback", "absent-model", "missing-id", "0"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("1..=60"));
    assert!(output.stdout.is_empty());
}

#[cfg(windows)]
#[test]
fn unavailable_output_allows_an_explicit_retry_in_the_same_process() {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_meetyai"))
        .args(["loopback", "absent-model", "missing-output-A", "1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"retry missing-output-B\nquit\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(!result.status.success());
    let log = String::from_utf8(result.stderr).unwrap();
    assert_eq!(
        log.matches("Сеанс не состоялся: Выбранный выход недоступен")
            .count(),
        2
    );
    assert!(!log.contains("ready "));
    assert!(result.stdout.is_empty());
}

#[cfg(windows)]
#[test]
fn missing_model_on_an_existing_output_never_offers_device_retry() {
    let cli = env!("CARGO_BIN_EXE_meetyai");
    let outputs = Command::new(cli).arg("outputs").output().unwrap();
    assert!(outputs.status.success());
    let list = String::from_utf8(outputs.stdout).unwrap();
    let Some((id, _)) = list.lines().next().and_then(|line| line.split_once('\t')) else {
        return;
    };
    let result = Command::new(cli)
        .args(["loopback", "absent-loopback-test-model", id, "1"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.contains("Не найден файл модели"));
    assert!(!error.contains("retry"));
    assert!(result.stdout.is_empty());
}

#[test]
fn missing_arguments_show_usage() {
    let output = Command::new(env!("CARGO_BIN_EXE_meetyai"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("Использование")
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn damaged_wav_is_rejected_before_model_loading() {
    let output = Command::new(env!("CARGO_BIN_EXE_meetyai"))
        .args([
            "absent-model",
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("Не удалось прочитать WAV")
    );
    assert!(output.stdout.is_empty());
}

#[cfg(windows)]
#[test]
fn select_validates_the_window_and_duration_before_accessing_windows() {
    for (seconds, window, error) in [
        ("0", "20", "1..=60"),
        ("61", "30", "1..=60"),
        ("10", "25", "20 или 30"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_meetyai"))
            .args(["select", "absent", "unused", seconds, window])
            .output()
            .unwrap();
        assert!(!result.status.success());
        let log = String::from_utf8(result.stderr).unwrap();
        assert!(log.contains(error));
        assert!(!log.contains("ready") && result.stdout.is_empty());
    }
}

#[cfg(windows)]
#[test]
fn select_retries_only_the_requested_output_without_opening_audio() {
    use std::io::Write;
    use std::process::Stdio;
    let mut process = Command::new(env!("CARGO_BIN_EXE_meetyai"))
        .args(["select", "absent", "missing-select-A", "10", "20"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"retry missing-select-B\nquit\n")
        .unwrap();
    let result = process.wait_with_output().unwrap();
    let log = String::from_utf8(result.stderr).unwrap();
    assert!(!result.status.success());
    assert!(
        log.contains("недоступен: missing-select-A")
            && log.contains("недоступен: missing-select-B")
    );
    assert!(!log.contains("ready") && result.stdout.is_empty());
}
