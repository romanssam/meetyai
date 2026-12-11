use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use meetyai::ring::ManualSelection;
use sherpa_onnx::OnlineRecognizer;

use crate::device::{self, CaptureEvent};
use crate::hotkeys::{self, Hotkeys, Shortcut};
use crate::live::{OutputError, SessionStop, console_input};
use crate::selection::{Command, Outcome, SelectionSession};
use crate::{CHUNK, Speech, recognizer};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Job = (Command, ManualSelection);

fn decode(
    asr: &OnlineRecognizer,
    clip: &ManualSelection,
    stopped: impl Fn() -> bool,
) -> Result<Option<String>> {
    if stopped() {
        return Ok(None);
    }
    let mut speech = Speech::new(asr);
    let mut block = Vec::with_capacity(CHUNK);
    for slice in clip.samples.chunks(CHUNK) {
        if stopped() {
            return Ok(None);
        }
        block.clear();
        block.extend(slice.iter().map(|s| s.value));
        speech.feed(&block)?;
    }
    if stopped() {
        return Ok(None);
    }
    Ok(Some(speech.finish()?))
}

fn run_jobs(
    asr: &OnlineRecognizer,
    jobs: mpsc::Receiver<Job>,
    stop: &SessionStop,
    attempt: &SessionStop,
) -> Result<()> {
    for (kind, clip) in jobs {
        let Some(text) = decode(asr, &clip, || stop.requested() || attempt.requested())? else {
            break;
        };
        stop.publish_if_running(|| {
            attempt.publish_if_running(|| {
                let mut out = io::stdout().lock();
                writeln!(
                    out,
                    "result {kind:?} samples={:?} final {}",
                    clip.sample_indices,
                    text.trim()
                )?;
                out.flush()
            })
        })?;
    }
    Ok(())
}

fn publish(outcomes: Vec<Outcome>, jobs: &mpsc::SyncSender<Job>) -> Result<()> {
    for outcome in outcomes {
        match outcome {
            Outcome::Started => eprintln!("manual-start"),
            Outcome::Cancelled => eprintln!("manual-cancel"),
            Outcome::Empty => eprintln!("empty: в выбранном интервале нет отсчётов"),
            Outcome::Selected { kind, clip } => {
                eprintln!(
                    "selected {kind:?} window={:?} samples={:?} count={}",
                    clip.meeting_window,
                    clip.sample_indices,
                    clip.samples.len()
                );
                match jobs.try_send((kind, clip)) {
                    Ok(()) => {}
                    Err(mpsc::TrySendError::Full(_)) => {
                        eprintln!("Распознаватель занят. Фрагмент не отправлен")
                    }
                    Err(mpsc::TrySendError::Disconnected(_)) => {
                        return Err("Распознаватель остановлен".into());
                    }
                }
            }
        }
    }
    Ok(())
}

struct Controls<'a> {
    keys: &'a Hotkeys,
    input: &'a mpsc::Receiver<String>,
    start: Duration,
    end: Duration,
}

impl Controls<'_> {
    fn poll(&self, selection: &mut SelectionSession) -> Result<Duration> {
        let batch = self.keys.drain()?;
        for (time, shortcut) in batch.events {
            let at = device::from_100ns(time);
            if !(self.start..self.end).contains(&at) {
                continue;
            }
            let command = match shortcut {
                Shortcut::Manual => Command::Manual,
                Shortcut::Lookback => Command::Lookback,
            };
            selection.command(at - self.start, command)?;
            eprintln!(
                "hotkey {shortcut:?} at={:?} (выбор ждёт подтверждённых аудиоданных)",
                at - self.start
            );
        }
        for line in self.input.try_iter() {
            match line.trim() {
                "cancel" => {
                    let now = device::from_100ns(hotkeys::now_100ns()?);
                    if (self.start..self.end).contains(&now) {
                        selection.command(now - self.start, Command::Cancel)?;
                    }
                }
                "stop" | "quit" => {}
                _ => eprintln!("Во время захвата доступны cancel и stop"),
            }
        }
        Ok(device::from_100ns(batch.before)
            .min(self.end)
            .saturating_sub(self.start))
    }
}

fn select_output(
    asr: &OnlineRecognizer,
    id: &str,
    duration: Duration,
    window: Duration,
    input: &mpsc::Receiver<String>,
    stop: &SessionStop,
    keys: Hotkeys,
) -> Result<()> {
    let attempt = SessionStop::default();
    let (sender, receiver) = mpsc::sync_channel(2);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let result = run_jobs(asr, receiver, stop, &attempt).map_err(|e| e.to_string());
            if result.is_err() {
                attempt.request();
            }
            result
        });
        let mut active = None;
        let result = device::capture_events(
            id,
            || stop.requested() || attempt.requested(),
            duration,
            |event| {
                if let CaptureEvent::Ready { rate, channels, at } = event {
                    let controls = Controls {
                        keys: &keys,
                        input,
                        start: at,
                        end: at + duration,
                    };
                    active = Some((
                        SelectionSession::new(rate, channels, Duration::ZERO, window)?,
                        controls,
                    ));
                    eprintln!(
                        "ready id={id} rate={rate} channels={channels} window={}s",
                        window.as_secs()
                    );
                    return Ok(());
                }
                if let CaptureEvent::End { at } = event {
                    let (mut selection, controls) =
                        active.take().ok_or("Выход не сообщил формат")?;
                    let elapsed = at - controls.start;
                    while controls.poll(&mut selection)? < elapsed {
                        if stop.requested() || attempt.requested() {
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    if stop.requested() || attempt.requested() {
                        return Ok(());
                    }
                    publish(selection.finish(elapsed)?, &sender)?;
                    eprintln!("capture-end: таймер, незавершённый ручной интервал сброшен");
                    return Ok(());
                }
                let (selection, controls) = active.as_mut().ok_or("Выход не сообщил формат")?;
                if let CaptureEvent::Packet {
                    at,
                    position,
                    samples,
                } = event
                {
                    return selection.packet(
                        at.checked_sub(controls.start)
                            .ok_or("Пакет до начала захвата")?,
                        position,
                        samples,
                    );
                }
                let before = controls.poll(selection)?;
                publish(selection.advance(before)?, &sender)?;
                Ok(())
            },
        );
        if result.is_err() {
            attempt.request();
        }
        drop(active);
        drop(keys);
        drop(sender);
        worker
            .join()
            .map_err(|_| "Поток распознавания аварийно завершился")??;
        result.map_err(|e| OutputError(device::capture_error(e.as_ref())).into())
    })
}

fn retry_command(command: &str, limit: Duration) -> Option<(String, Duration)> {
    let mut fields = command.split_whitespace();
    if fields.next()? != "retry" {
        return None;
    }
    let id = fields.next()?;
    let duration = match fields.next() {
        Some(arg) => crate::capture_duration(Path::new(arg)).ok()?,
        None => limit,
    };
    (duration <= limit && fields.next().is_none()).then(|| (id.to_owned(), duration))
}

fn next_output(
    input: &mpsc::Receiver<String>,
    error: &dyn Error,
    limit: Duration,
) -> Option<(String, Duration)> {
    eprintln!(
        "Сеанс не состоялся: {error}. Захват закрыт. Введите retry <ID выхода> [секунды] или quit."
    );
    for line in input {
        match line.trim() {
            "quit" | "stop" => return None,
            command => {
                if let Some(choice) = retry_command(command, limit) {
                    return Some(choice);
                }
                eprintln!(
                    "Введите retry <ID выхода> [1..={}] или quit",
                    limit.as_secs()
                );
            }
        }
    }
    None
}
fn with_reselection(
    initial: &str,
    duration: Duration,
    input: &mpsc::Receiver<String>,
    mut capture: impl FnMut(&str, Duration) -> Result<()>,
) -> Result<()> {
    let mut id = initial.to_owned();
    let mut capture_for = duration;
    loop {
        match capture(&id, capture_for) {
            Err(e) if e.is::<OutputError>() => match next_output(input, e.as_ref(), capture_for) {
                Some(choice) => (id, capture_for) = choice,
                None => return Err(e),
            },
            other => return other,
        }
    }
}

pub fn run(model: &Path, initial: &str, duration: Duration, window: Duration) -> Result<()> {
    let stop = Arc::new(SessionStop::default());
    let input = console_input(&stop);
    let mut asr = None;
    with_reselection(initial, duration, &input, |id, capture_for| {
        let name = device::output_name(id).map_err(|e| OutputError(e.to_string()))?;
        if stop.requested() {
            return Ok(());
        }
        let asr = match &asr {
            Some(asr) => asr,
            None => asr.insert(recognizer(model)?),
        };
        let keys = Hotkeys::register()?;
        eprintln!(
            "Выбран выход {name}. Ctrl+Alt+F9 — назад, Ctrl+Alt+F10 — начало/конец. В терминале: cancel или stop."
        );
        select_output(asr, id, capture_for, window, &input, &stop, keys)
    })?;
    if stop.requested() {
        eprintln!("Остановлено. Буферы очищены");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use hound::WavReader;

    #[test]
    fn device_loss_requires_an_explicit_choice_before_the_next_attempt() {
        let (commands, input) = mpsc::channel();
        let mut opened = Vec::new();
        let limit = Duration::from_secs(45);
        with_reselection("first", limit, &input, |id, time| {
            opened.push((id.to_owned(), time));
            if id == "first" {
                commands.send("cancel".into()).unwrap();
                commands.send("retry second 5".into()).unwrap();
                return Err(OutputError("Устройство отключено".into()).into());
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(
            opened,
            [
                ("first".into(), limit),
                ("second".into(), Duration::from_secs(5))
            ]
        );
        let other = with_reselection("second", limit, &input, |_, _| Err("Ошибка модели".into()));
        assert_eq!(other.unwrap_err().to_string(), "Ошибка модели");
    }

    #[test]
    fn stop_or_a_lost_output_suppresses_pending_transcripts() {
        for lost in [true, false] {
            let session = SessionStop::default();
            let attempt = SessionStop::default();
            if lost {
                attempt.request();
            } else {
                session.request();
            }
            session
                .publish_if_running(|| attempt.publish_if_running(|| panic!("stale transcript")))
                .unwrap();
        }
    }

    #[test]
    fn retry_can_shorten_but_never_extend_capture() {
        let limit = Duration::from_secs(45);
        assert_eq!(
            retry_command("retry endpoint", limit),
            Some(("endpoint".into(), limit))
        );
        assert_eq!(
            retry_command("retry endpoint 5", limit),
            Some(("endpoint".into(), Duration::from_secs(5)))
        );
        for command in [
            "retry",
            "retry endpoint 46",
            "retry endpoint 0",
            "retry endpoint 5 more",
        ] {
            assert!(retry_command(command, limit).is_none());
        }
    }

    #[test]
    #[ignore = "requires local Russian T-one and two synthetic speech marker WAVs, uses no device"]
    fn transcribes_the_words_in_each_selected_interval() {
        let model = std::env::var_os("MEETYAI_TEST_MODEL").unwrap();
        let directory = std::env::var_os("MEETYAI_TEST_MARKERS").unwrap();
        let asr = recognizer(Path::new(&model)).unwrap();
        let rate = meetyai::SAMPLE_RATE;
        let mut audio = vec![0.0; rate as usize * 14];
        for (start, file) in [(1, "marker-alpha.wav"), (8, "marker-beta.wav")] {
            let mut reader = WavReader::open(Path::new(&directory).join(file)).unwrap();
            assert_eq!(
                (
                    reader.spec().channels,
                    reader.spec().sample_rate,
                    reader.spec().bits_per_sample
                ),
                (1, rate, 16)
            );
            for (i, value) in reader.samples::<i16>().enumerate() {
                audio[start * rate as usize + i] = f32::from(value.unwrap()) / 32768.0;
            }
        }
        let mut session =
            SelectionSession::new(rate, 1, Duration::ZERO, Duration::from_secs(20)).unwrap();
        for (at, command) in [
            (5, Command::Lookback),
            (7, Command::Manual),
            (13, Command::Manual),
        ] {
            session.command(Duration::from_secs(at), command).unwrap();
        }
        for (index, packet) in audio.chunks(160).enumerate() {
            session
                .packet(
                    Duration::from_millis(index as u64 * 20),
                    index as u64 * 160,
                    packet,
                )
                .unwrap();
        }
        let mut checked = Vec::new();
        for result in session.finish(Duration::from_secs(14)).unwrap() {
            if let Outcome::Selected { kind, clip } = result {
                let reference =
                    &audio[clip.sample_indices.start as usize..clip.sample_indices.end as usize];
                assert!(
                    clip.samples
                        .iter()
                        .map(|s| s.value.to_bits())
                        .eq(reference.iter().map(|s| s.to_bits()))
                );
                let text = decode(&asr, &clip, || false)
                    .unwrap()
                    .unwrap()
                    .to_lowercase();
                println!(
                    "{kind:?}  window={:?}  samples={:?}  PCM=identical  final={text}",
                    clip.meeting_window, clip.sample_indices
                );
                checked.push((kind, clip.sample_indices, text));
            }
        }
        assert_eq!(checked.len(), 2);
        assert_eq!(
            (&checked[0].0, &checked[0].1),
            (&Command::Lookback, &(0..40_000))
        );
        assert_eq!(
            (&checked[1].0, &checked[1].1),
            (&Command::Manual, &(56_000..104_000))
        );
        assert!(checked[0].2.contains("альфа") && !checked[0].2.contains("бета"));
        assert!(checked[1].2.contains("второй маркер") && !checked[1].2.contains("альфа"));
    }
}
