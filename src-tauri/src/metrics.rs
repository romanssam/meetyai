use std::{fs::OpenOptions, io::Write, path::PathBuf, time::Instant};

pub(crate) fn elapsed(name: &'static str, start: Instant) {
    if std::env::var_os("MEETYAI_METRICS").as_deref() != Some("1".as_ref()) {
        return;
    }
    let Some(root) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let path = PathBuf::from(root).join("meetyai/metrics.jsonl");
    let micros = start.elapsed().as_micros();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    if let Ok(mut file) = OpenOptions::new().append(true).create(true).open(path) {
        let row = format!(r#"{{"stage":"{name}","us":{micros},"at":{stamp}}}"#);
        let _ = file.write_all(format!("{row}\n").as_bytes());
    }
}
