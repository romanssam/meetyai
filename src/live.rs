use std::error::Error;
use std::fmt;
use std::io::{self, BufRead};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use crate::device;
use crate::normalize::Normalizer;
use crate::{CHUNK, Speech, print_final, print_partial};

pub fn outputs() -> Result<(), Box<dyn Error>> {
    let outputs = device::list_outputs()?;
    for (id, name) in &outputs {
        println!("{id}\t{name}");
    }
    if outputs.is_empty() {
        eprintln!("Нет активных выходов Windows");
    }
    Ok(())
}

enum Event {
    Start(u32, usize),
    Packet(Vec<f32>),
}

#[derive(Debug)]
pub(super) struct OutputError(pub(super) String);

impl fmt::Display for OutputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for OutputError {}

#[derive(Default)]
pub(super) struct SessionStop {
    requested: AtomicBool,
    publishing: Mutex<()>,
}

impl SessionStop {
    pub(super) fn requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    pub(super) fn request(&self) {
        self.requested.store(true, Ordering::Release);
        drop(self.publishing.lock().unwrap());
    }

    pub(super) fn publish_if_running(
        &self,
        publish: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let _publishing = self.publishing.lock().unwrap();
        if !self.requested() {
            publish()?;
        }
        Ok(())
    }

    fn decode_and_publish<T>(
        &self,
        decode: impl FnOnce() -> Result<T, Box<dyn Error>>,
        publish: impl FnOnce(T) -> io::Result<()>,
    ) -> Result<bool, Box<dyn Error>> {
        if self.requested() {
            return Ok(false);
        }
        let result = decode();
        let _publishing = self.publishing.lock().unwrap();
        if self.requested() {
            return Ok(false);
        }
        publish(result?)?;
        Ok(true)
    }
}

fn session(
    model: &Path,
    id: &str,
    duration: Duration,
    stop: &SessionStop,
) -> Result<(), Box<dyn Error>> {
    let name = device::output_name(id).map_err(|e| OutputError(e.to_string()))?;
    let asr = crate::recognizer(model)?;
    let mut speech = Speech::new(&asr);
    if stop.requested() {
        eprintln!("Остановлено до открытия выхода");
        return Ok(());
    }
    let (tx, rx) = mpsc::sync_channel(64);
    let mut normalizer = None;
    let mut pending = Vec::new();
    let mut frames = 0_u64;
    let mut packets = 0_u64;
    let mut channels = 0;
    let failed = AtomicBool::new(false);
    let finished = std::thread::scope(|scope| -> Result<bool, Box<dyn Error>> {
        let failed = &failed;
        let worker = scope.spawn(move || {
            device::capture(
                id,
                || stop.requested() || failed.load(Ordering::Acquire),
                duration,
                |rate, channels| {
                    let _ = tx.send(Event::Start(rate, channels));
                },
                |data| {
                    tx.try_send(Event::Packet(data.to_vec()))
                        .map_err(|err| match err {
                            mpsc::TrySendError::Full(_) => {
                                "Разрыв потока: очередь аудиопакетов заполнена".into()
                            }
                            mpsc::TrySendError::Disconnected(_) => {
                                "Приём аудиопакетов завершён".into()
                            }
                        })
                },
            )
            .map_err(|e| device::capture_error(e.as_ref()))
        });
        let processing = (|| -> Result<(), Box<dyn Error>> {
            'events: for event in rx {
                if stop.requested() {
                    break;
                }
                match event {
                    Event::Start(rate, count) => {
                        normalizer = Some(
                            Normalizer::new(rate, count).map_err(|e| OutputError(e.to_string()))?,
                        );
                        channels = count;
                        eprintln!(
                            "ready id={id} name={name} rate={rate} channels={channels} target=8000"
                        );
                    }
                    Event::Packet(data) => {
                        let converter = normalizer.as_mut().ok_or("Пакет до объявления формата")?;
                        let mono = normalize_packet(converter, &data)?;
                        frames += (data.len() / channels) as u64;
                        packets += 1;
                        pending.extend(mono);
                        let complete = pending.len() / CHUNK * CHUNK;
                        for block in pending[..complete].chunks(CHUNK) {
                            if !stop.decode_and_publish(
                                || speech.feed(block),
                                |part| print_partial(part, None),
                            )? {
                                break 'events;
                            }
                        }
                        pending.drain(..complete);
                    }
                }
            }
            Ok(())
        })();
        if processing.is_err() {
            failed.store(true, Ordering::Release);
        }
        let captured = worker
            .join()
            .map_err(|_| "Поток WASAPI аварийно завершился")?;
        processing?;
        if stop.requested() {
            return Ok(false);
        }
        captured.map_err(OutputError)?;
        let mut converter = normalizer.ok_or("Выход не сообщил формат")?;
        if frames == 0 {
            eprintln!("За время проверки WASAPI не выдал пакетов");
        }
        pending.extend(converter.finish());
        if !stop.decode_and_publish(|| speech.feed(&pending), |part| print_partial(part, None))? {
            return Ok(false);
        }
        let sent = speech.sent;
        stop.decode_and_publish(
            || speech.finish(),
            |text| {
                eprintln!(
                    "capture-end packets={packets} frames={frames} mono8k={sent} причина=таймер"
                );
                print_final(&text)
            },
        )
    })?;
    if !finished {
        eprintln!("Остановлено. Захват закрыт, финала нет");
    }
    Ok(())
}

pub(super) fn console_input(stop: &Arc<SessionStop>) -> mpsc::Receiver<String> {
    let input_stop = Arc::clone(stop);
    let (commands, input) = mpsc::channel();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if matches!(line.trim(), "stop" | "quit") {
                input_stop.request();
            }
            if commands.send(line).is_err() {
                return;
            }
        }
        input_stop.request();
    });
    input
}

pub fn run(model: &Path, initial: &str, duration: Duration) -> Result<(), Box<dyn Error>> {
    let stop = Arc::new(SessionStop::default());
    let input = console_input(&stop);
    let mut id = initial.to_owned();
    loop {
        match session(model, &id, duration, &stop) {
            Ok(()) => return Ok(()),
            Err(e) if e.is::<OutputError>() => {
                eprintln!(
                    "Сеанс не состоялся: {e}. Для выбора введите retry <ID выхода> или quit для выхода."
                );
                loop {
                    match input.recv() {
                        Ok(line) if line.trim().starts_with("retry ") => {
                            id = line.trim()[6..].trim().to_owned();
                            break;
                        }
                        Ok(line) if !matches!(line.trim(), "stop" | "quit") => {
                            eprintln!("Введите retry <ID выхода> или quit");
                        }
                        _ => return Err(e),
                    }
                }
            }
            Err(e) => return Err(e),
        }
    }
}

fn normalize_packet(converter: &mut Normalizer, data: &[f32]) -> Result<Vec<f32>, OutputError> {
    converter.push(data).map_err(|e| OutputError(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_device_packet_allows_output_retry() {
        let mut converter = Normalizer::new(48000, 2).unwrap();
        let error: Box<dyn Error> = normalize_packet(&mut converter, &[f32::NAN, 0.0])
            .unwrap_err()
            .into();
        assert!(error.is::<OutputError>());
        assert!(error.to_string().contains("неконечный отсчёт"));
    }

    #[test]
    fn stopping_during_decode_suppresses_its_result() {
        let stop = SessionStop::default();
        let published = stop
            .decode_and_publish(
                || {
                    stop.request();
                    Ok("готовый текст")
                },
                |_| panic!("Результат после остановки попал в вывод"),
            )
            .unwrap();
        assert!(!published);
    }

    #[test]
    fn stopping_before_decode_skips_both_steps() {
        let stop = SessionStop::default();
        stop.request();
        let published = stop
            .decode_and_publish(
                || -> Result<(), Box<dyn Error>> {
                    panic!("Декодирование после остановки")
                },
                |_| panic!("Публикация после остановки"),
            )
            .unwrap();
        assert!(!published);
    }

    #[test]
    fn decode_and_output_errors_reach_the_caller() {
        let stop = SessionStop::default();
        let decode_error = stop
            .decode_and_publish(
                || Err::<(), _>("ошибка распознавания".into()),
                |_| panic!("Публикация после ошибки распознавания"),
            )
            .unwrap_err();
        assert_eq!(decode_error.to_string(), "ошибка распознавания");
        let output_error = stop
            .decode_and_publish(
                || Ok("результат"),
                |text| {
                    assert_eq!(text, "результат");
                    Err(io::Error::other("ошибка вывода"))
                },
            )
            .unwrap_err();
        assert_eq!(output_error.to_string(), "ошибка вывода");
    }
}
