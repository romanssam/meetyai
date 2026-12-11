use std::process::Command;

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
