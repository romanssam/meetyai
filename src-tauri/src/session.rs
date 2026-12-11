use std::error::Error;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::time::Duration;

use meetyai::device::{CaptureControl, CaptureEvent, Source, from_100ns};
use meetyai::hotkeys::{Hotkeys, Shortcut, now_100ns};
use meetyai::ring::ManualSelection;
use meetyai::selection::{SelectionSession, TimelineStep};
use meetyai::speech::{Transcript, Update, decode_clip, recognizer};
use sherpa_onnx::OnlineRecognizer;

use super::{Config, Event, input, source_id};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Emit<'a> = &'a (dyn Fn(Event) + Sync);
const PAUSE: Duration = Duration::from_millis(1200);

enum Audio {
    Ready(u32, usize),
    Packet(Duration, u64, Vec<f32>),
    Idle(Duration),
}

fn read_source(
    source: Source,
    id: &str,
    control: impl Fn() -> CaptureControl,
    packets: &SyncSender<(Source, Audio)>,
) -> Result<()> {
    input::capture(source, id, control, |event| {
        let message = match event {
            CaptureEvent::Ready { rate, channels, .. } => Audio::Ready(rate, channels),
            CaptureEvent::Packet {
                at,
                position,
                samples,
            } => Audio::Packet(at, position, samples.to_vec()),
            CaptureEvent::Idle { before } => Audio::Idle(before),
            CaptureEvent::Tick | CaptureEvent::End { .. } => return Ok(()),
        };
        packets.try_send((source, message)).map_err(|err| match err {
            mpsc::TrySendError::Full(_) => "Переполнена очередь звука. Закройте приложения с высокой нагрузкой и повторите захват.".into(),
            mpsc::TrySendError::Disconnected(_) => "Сеанс завершён".into(),
        })
    })
}

#[derive(Clone, Copy)]
struct Mark {
    id: u64,
    start: Duration,
    end: Duration,
}

#[derive(Clone, Copy)]
enum MarkCommand {
    OpenManual,
    CloseManual(Mark),
    Lookback(Mark),
}

struct Job {
    mark: Mark,
    source: Source,
    clip: ManualSelection,
}

fn selection_event(source: Source, mark: Mark, text: String) -> Event {
    Event::Selection {
        id: mark.id,
        source: source_id(source),
        start_ms: mark.start.as_millis() as u64,
        end_ms: mark.end.as_millis() as u64,
        text,
    }
}

fn decode_selections(
    model: &Path,
    jobs: mpsc::Receiver<Job>,
    stopped: impl Fn() -> bool,
    emit: Emit<'_>,
) {
    let mut asr = None;
    for job in jobs {
        if stopped() {
            break;
        }
        let result = (|| -> Result<Option<String>> {
            if asr.is_none() {
                asr = Some(recognizer(model)?);
            }
            decode_clip(
                asr.as_ref().unwrap(),
                job.clip.samples.iter().map(|s| s.value),
                &stopped,
            )
        })();
        if stopped() {
            break;
        }
        match result {
            Ok(Some(text)) => emit(selection_event(job.source, job.mark, text)),
            Ok(None) => break,
            Err(e) => emit(Event::Notice {
                message: format!(
                    "{}: не удалось распознать выделение. {e}",
                    job.source.label()
                ),
            }),
        }
    }
}

struct Track<'a> {
    source: Source,
    selection: SelectionSession<MarkCommand>,
    speech: TrackSpeech<'a>,
    idle: Option<Duration>,
}

struct ManualSpeech<'a> {
    transcript: Transcript<'a>,
    text: String,
}

impl ManualSpeech<'_> {
    fn collect(&mut self, updates: Vec<Update>) {
        for update in updates.into_iter().filter(|u| u.final_text) {
            if !self.text.is_empty() {
                self.text.push(' ');
            }
            self.text.push_str(&update.text);
        }
    }

    fn pause(&mut self) -> Result<()> {
        let updates = self.transcript.pause()?;
        self.collect(updates);
        Ok(())
    }
}

struct TrackSpeech<'a> {
    asr: &'a OnlineRecognizer,
    transcript: Transcript<'a>,
    manual: Option<ManualSpeech<'a>>,
    last_sample: Option<Duration>,
}

impl<'a> Track<'a> {
    fn new(
        asr: &'a OnlineRecognizer,
        source: Source,
        rate: u32,
        channels: usize,
        window: Duration,
    ) -> Result<Self> {
        Ok(Self {
            source,
            selection: SelectionSession::new(rate, channels, Duration::ZERO, window)?,
            speech: TrackSpeech {
                asr,
                transcript: Transcript::new(asr),
                manual: None,
                last_sample: None,
            },
            idle: None,
        })
    }

    fn advance(&mut self, before: Duration, jobs: &SyncSender<Job>, emit: Emit<'_>) -> Result<()> {
        self.selection.advance_events(before, |step| {
            self.speech.observe(step, self.source, jobs, emit)
        })?;
        if let Some(idle) = self.idle {
            self.speech
                .pause_before(idle.min(before), self.source, emit)?;
        }
        Ok(())
    }

    fn finish(mut self, at: Duration, jobs: &SyncSender<Job>, emit: Emit<'_>) -> Result<()> {
        self.selection.finish_events(at, |step| {
            self.speech.observe(step, self.source, jobs, emit)
        })
    }
}

fn publish_lines(updates: Vec<Update>, source: Source, emit: Emit<'_>) {
    for update in updates {
        emit(Event::Line {
            source: source_id(source),
            id: update.id,
            text: update.text,
            final_text: update.final_text,
        });
    }
}

impl TrackSpeech<'_> {
    fn pause_before(&mut self, at: Duration, source: Source, emit: Emit<'_>) -> Result<()> {
        if self
            .last_sample
            .is_some_and(|last| at.saturating_sub(last) >= PAUSE)
        {
            publish_lines(self.transcript.pause()?, source, emit);
            if let Some(manual) = &mut self.manual {
                manual.pause()?;
            }
            self.last_sample = None;
        }
        Ok(())
    }

    fn observe(
        &mut self,
        step: TimelineStep<'_, MarkCommand>,
        source: Source,
        jobs: &SyncSender<Job>,
        emit: Emit<'_>,
    ) -> Result<()> {
        match step {
            TimelineStep::Samples(samples) => {
                for group in samples.chunk_by(|a, b| b.at.saturating_sub(a.at) < PAUSE) {
                    self.pause_before(group[0].at, source, emit)?;
                    let block: Vec<_> = group.iter().map(|s| s.value).collect();
                    publish_lines(self.transcript.push(&block)?, source, emit);
                    if let Some(manual) = &mut self.manual {
                        let updates = manual.transcript.push(&block)?;
                        manual.collect(updates);
                    }
                    self.last_sample = group.last().map(|s| s.at);
                }
            }
            TimelineStep::Boundary(MarkCommand::OpenManual, _) => {
                self.manual = Some(ManualSpeech {
                    transcript: Transcript::new(self.asr),
                    text: String::new(),
                });
            }
            TimelineStep::Boundary(MarkCommand::CloseManual(mark), _) => {
                let mut manual = self
                    .manual
                    .take()
                    .ok_or("Нет открытого ручного интервала")?;
                manual.pause()?;
                emit(selection_event(source, mark, manual.text));
            }
            TimelineStep::Boundary(MarkCommand::Lookback(mark), boundary) => {
                let Some(clip) = boundary.lookback() else {
                    emit(selection_event(source, mark, String::new()));
                    return Ok(());
                };
                match jobs.try_send(Job { mark, source, clip }) {
                    Ok(()) => {}
                    Err(mpsc::TrySendError::Full(_)) => emit(Event::Notice {
                        message: format!(
                            "{}: очередь выделений заполнена. Повторите выделение позже.",
                            source.label()
                        ),
                    }),
                    Err(mpsc::TrySendError::Disconnected(_)) => {
                        return Err("Обработка выделений остановлена".into());
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Marks {
    next_id: u64,
    open: Option<Duration>,
}

impl Marks {
    fn press(
        &mut self,
        key: Shortcut,
        at: Duration,
        window: Duration,
        emit: Emit<'_>,
    ) -> MarkCommand {
        let start = match key {
            Shortcut::Lookback => at.saturating_sub(window),
            Shortcut::Manual => {
                let start = self.open.take();
                emit(Event::Manual {
                    open: start.is_none(),
                    at_ms: at.as_millis() as u64,
                });
                let Some(start) = start else {
                    self.open = Some(at);
                    return MarkCommand::OpenManual;
                };
                start
            }
        };
        self.next_id += 1;
        let mark = Mark {
            id: self.next_id,
            start,
            end: at,
        };
        match key {
            Shortcut::Lookback => MarkCommand::Lookback(mark),
            Shortcut::Manual => MarkCommand::CloseManual(mark),
        }
    }
}

fn capture_disconnected(stopping: bool, failure: Option<String>) -> Result<()> {
    match (failure, stopping) {
        (Some(cause), _) => Err(cause.into()),
        (None, true) => Ok(()),
        (None, false) => Err("Поток звука закрылся. Повторите захват.".into()),
    }
}

pub(super) fn run(config: &Config, model: &Path, stop: &super::Stop, emit: Emit<'_>) -> Result<()> {
    let keys = Hotkeys::register()?;
    let asr = recognizer(model)
        .map_err(|e| format!("Не удалось открыть локальную модель. Проверьте папку T-one. {e}"))?;
    if stop.requested() {
        return Ok(());
    }
    let origin = from_100ns(now_100ns()?);
    let window = Duration::from_secs(config.lookback);
    let mut sources = vec![(Source::System, config.output.as_str())];
    if let Some(id) = config.microphone.as_deref() {
        sources.push((Source::Microphone, id));
    }
    let done = AtomicBool::new(false);
    let control = || {
        if done.load(Ordering::Acquire) {
            CaptureControl::Abort
        } else {
            stop.capture_control()
        }
    };
    let stopped = || control() != CaptureControl::Running;
    std::thread::scope(|scope| {
        let (packets, rx) = mpsc::sync_channel(512);
        let (failures, errors) = mpsc::channel();
        let (jobs, pending) = mpsc::sync_channel(4);
        let clips = scope.spawn(|| {
            decode_selections(model, pending, || stop.abort.load(Ordering::Acquire), emit)
        });
        for &(source, id) in &sources {
            let packets = packets.clone();
            let failures = failures.clone();
            scope.spawn(move || {
                if let Err(e) = read_source(source, id, control, &packets) {
                    let _ = failures.send(format!(
                        "{e}. Проверьте выбранное устройство и повторите захват."
                    ));
                }
            });
        }
        drop(packets);
        let result = (|| -> Result<()> {
            let mut tracks: Vec<Track<'_>> = Vec::new();
            let mut marks = Marks::default();
            let mut running_since = None;
            loop {
                if stop.abort.load(Ordering::Acquire) {
                    break;
                }
                if let Ok(error) = errors.try_recv() {
                    return Err(error.into());
                }
                let mut ended = false;
                match rx.recv_timeout(Duration::from_millis(8)) {
                    Ok((source, Audio::Ready(rate, channels))) => {
                        tracks.push(Track::new(&asr, source, rate, channels, window).map_err(
                            |e| {
                                format!(
                                    "{}: {e}. Выберите другой формат или устройство.",
                                    source.label()
                                )
                            },
                        )?);
                        if tracks.len() == sources.len() {
                            running_since = Some(from_100ns(now_100ns()?));
                            emit(Event::Status {
                                state: "running",
                                message: sources
                                    .iter()
                                    .map(|(s, _)| s.label())
                                    .collect::<Vec<_>>()
                                    .join(" + "),
                            });
                        }
                    }
                    Ok((source, audio)) => {
                        let track = tracks
                            .iter_mut()
                            .find(|t| t.source == source)
                            .ok_or("Пакет до открытия устройства")?;
                        match audio {
                            Audio::Packet(at, pos, samples) => track
                                .selection
                                .packet(at.saturating_sub(origin), pos, &samples)
                                .map_err(|e| {
                                    format!("{}: {e}. Проверьте формат устройства.", source.label())
                                })?,
                            Audio::Idle(at) => {
                                let before = at.saturating_sub(origin);
                                track.selection.idle(before).map_err(|e| {
                                    format!("{}: {e}. Проверьте устройство.", source.label())
                                })?;
                                track.idle = Some(before);
                            }
                            Audio::Ready(..) => unreachable!(),
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        capture_disconnected(stopped(), errors.try_recv().ok())?;
                        ended = true;
                    }
                }
                let batch = keys.drain()?;
                for (when, key) in batch.events {
                    let time = from_100ns(when);
                    if !stop.accepts_key(when) || running_since.is_none_or(|start| time < start) {
                        continue;
                    }
                    let at = time.saturating_sub(origin);
                    let command = marks.press(key, at, window, emit);
                    for track in &mut tracks {
                        track.selection.command(at, command)?;
                    }
                }
                let before = from_100ns(batch.before).saturating_sub(origin);
                if ended {
                    let at = from_100ns(now_100ns()?).saturating_sub(origin);
                    for track in tracks {
                        track.finish(at, &jobs, emit)?;
                    }
                    break;
                }
                for track in &mut tracks {
                    track.advance(before, &jobs, emit).map_err(|e| {
                        format!("{}: {e}. Начните новый сеанс.", track.source.label())
                    })?;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            stop.abort.store(true, Ordering::Release);
        }
        done.store(true, Ordering::Release);
        drop(jobs);
        clips
            .join()
            .map_err(|_| "Поток выделений завершился с ошибкой")?;
        result
    })
}
