use std::collections::VecDeque;
use std::error::Error;
use std::time::Duration;

use crate::SAMPLE_RATE;
use crate::ring::{AudioRing, ManualSelection, TimedSample};

use crate::normalize::Normalizer;

type SelectionResult<T> = Result<T, Box<dyn Error>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Manual,
    Lookback,
    Cancel,
}

pub enum Outcome {
    Started,
    Cancelled,
    Empty,
    Selected {
        kind: Command,
        clip: ManualSelection,
    },
}

struct PacketSpan {
    at: Duration,
    first: u64,
    frames: u64,
    length: Option<Duration>,
}

impl PacketSpan {
    fn sample_time(&self, output: u64, rate: u32) -> Option<Duration> {
        let scale = u128::from(SAMPLE_RATE);
        let offset = u128::from(output) * u128::from(rate) - u128::from(self.first) * scale;
        let extent = u128::from(self.frames) * scale;
        if offset >= extent {
            return None;
        }
        self.length.map(|length| {
            self.at + Duration::from_nanos((length.as_nanos() * offset / extent) as u64)
        })
    }
}

fn frame_duration(frames: u64, rate: u32) -> Duration {
    let rate = u64::from(rate);
    Duration::from_secs(frames / rate)
        + Duration::from_nanos((frames % rate) * 1_000_000_000 / rate)
}

struct AudioTimeline {
    rate: u32,
    channels: usize,
    normalizer: Normalizer,
    next_position: Option<u64>,
    input_frames: u64,
    output_frames: u64,
    spans: VecDeque<PacketSpan>,
    mono: VecDeque<f32>,
    timed: VecDeque<TimedSample>,
    before: Duration,
}

impl AudioTimeline {
    fn new(rate: u32, channels: usize, since: Duration) -> SelectionResult<Self> {
        Ok(Self {
            rate,
            channels,
            normalizer: Normalizer::new(rate, channels)?,
            next_position: None,
            input_frames: 0,
            output_frames: 0,
            spans: VecDeque::new(),
            mono: VecDeque::new(),
            timed: VecDeque::new(),
            before: since,
        })
    }

    fn packet(&mut self, at: Duration, position: u64, data: &[f32]) -> SelectionResult<()> {
        if data.is_empty() {
            return Ok(());
        }
        if !data.len().is_multiple_of(self.channels) || at < self.before {
            return Err("Недопустимый размер или время пакета WASAPI".into());
        }
        let frames = (data.len() / self.channels) as u64;
        if let Some(last) = self.spans.back() {
            let expected = self.next_position.ok_or("Нет позиции прошлого пакета")?;
            if position < expected || at <= last.at {
                return Err("Обратный порядок времени или кадров WASAPI".into());
            }
            let measured = at - last.at;
            let nominal = frame_duration(last.frames, self.rate);
            if position != expected || measured > nominal + Duration::from_millis(2) {
                self.reset_segment(measured.min(nominal))?;
            } else {
                self.spans.back_mut().unwrap().length = Some(measured);
            }
        }
        self.spans.push_back(PacketSpan {
            at,
            first: self.input_frames,
            frames,
            length: None,
        });
        self.input_frames = self
            .input_frames
            .checked_add(frames)
            .ok_or("Переполнение числа кадров")?;
        self.next_position = Some(
            position
                .checked_add(frames)
                .ok_or("Переполнение позиции WASAPI")?,
        );
        self.mono.extend(self.normalizer.push(data)?);
        self.map_samples();
        Ok(())
    }

    fn map_samples(&mut self) {
        while let Some(span) = self.spans.front() {
            let Some(length) = span.length else {
                self.before = span.at;
                break;
            };
            if let Some(at) = span.sample_time(self.output_frames, self.rate) {
                self.before = at;
                let Some(value) = self.mono.pop_front() else {
                    break;
                };
                self.timed.push_back(TimedSample { at, value });
                self.output_frames += 1;
            } else {
                self.before = span.at + length;
                self.spans.pop_front();
            }
        }
    }

    fn close_segment(&mut self, last_length: Duration) -> SelectionResult<()> {
        if let Some(span) = self.spans.back_mut() {
            span.length = Some(last_length);
        }
        self.mono.extend(self.normalizer.finish());
        self.map_samples();
        if !self.mono.is_empty() || !self.spans.is_empty() {
            return Err("Число отсчётов фильтра не совпало с длиной потока".into());
        }
        Ok(())
    }

    fn reset_segment(&mut self, last_length: Duration) -> SelectionResult<()> {
        self.close_segment(last_length)?;
        self.normalizer = Normalizer::new(self.rate, self.channels)?;
        self.input_frames = 0;
        self.output_frames = 0;
        Ok(())
    }

    fn idle(&mut self, before: Duration) -> SelectionResult<()> {
        if let Some(last) = self.spans.back() {
            let nominal = frame_duration(last.frames, self.rate);
            if before < last.at + nominal {
                return Ok(());
            }
            self.reset_segment(nominal)?;
        }
        self.before = self.before.max(before);
        Ok(())
    }
}

pub enum TimelineStep<'a, C> {
    Samples(&'a [TimedSample]),
    Boundary(C, SelectionBoundary<'a>),
}

pub struct SelectionBoundary<'a> {
    at: Duration,
    window: Duration,
    ring: &'a mut AudioRing,
}

impl SelectionBoundary<'_> {
    pub fn lookback(&self) -> Option<ManualSelection> {
        self.ring
            .lookback(self.at, self.window)
            .map(|clip| ManualSelection {
                meeting_window: clip.meeting_window,
                sample_indices: clip.sample_indices,
                samples: clip.samples.cloned().collect(),
            })
    }

    fn apply(self, kind: Command) -> Outcome {
        match kind {
            Command::Cancel => {
                self.ring.cancel_manual();
                Outcome::Cancelled
            }
            Command::Manual => {
                let done = self.ring.manual_key_down(self.at);
                self.ring.manual_key_up();
                if self.ring.is_manual_open() {
                    Outcome::Started
                } else {
                    done.map_or(Outcome::Empty, |clip| Outcome::Selected { kind, clip })
                }
            }
            Command::Lookback => self
                .lookback()
                .map_or(Outcome::Empty, |clip| Outcome::Selected { kind, clip }),
        }
    }
}

pub struct SelectionSession<C = Command> {
    audio: AudioTimeline,
    ring: AudioRing,
    lookback: Duration,
    commands: VecDeque<(Duration, C)>,
    keys_before: Duration,
}

impl<C> SelectionSession<C> {
    pub fn new(
        rate: u32,
        channels: usize,
        since: Duration,
        lookback: Duration,
    ) -> SelectionResult<Self> {
        if ![Duration::from_secs(20), Duration::from_secs(30)].contains(&lookback) {
            return Err("Для выбора назад укажите 20 или 30 секунд".into());
        }
        let mut ring = AudioRing::default();
        ring.resume(since)?;
        Ok(Self {
            audio: AudioTimeline::new(rate, channels, since)?,
            ring,
            lookback,
            commands: VecDeque::new(),
            keys_before: since,
        })
    }

    pub fn packet(&mut self, at: Duration, position: u64, data: &[f32]) -> SelectionResult<()> {
        self.audio.packet(at, position, data)
    }

    pub fn idle(&mut self, before: Duration) -> SelectionResult<()> {
        self.audio.idle(before)
    }

    pub fn command(&mut self, at: Duration, command: C) -> SelectionResult<()> {
        if at < self.keys_before {
            return Err("Команда пришла позже подтверждённой границы клавиатуры".into());
        }
        let index = self.commands.partition_point(|(other, _)| *other <= at);
        self.commands.insert(index, (at, command));
        Ok(())
    }

    fn push_before(
        &mut self,
        before: Duration,
        visit: &mut impl FnMut(TimelineStep<'_, C>) -> SelectionResult<()>,
    ) -> SelectionResult<()> {
        let samples = &mut self.audio.timed;
        let count = samples.partition_point(|sample| sample.at < before);
        let block = &samples.make_contiguous()[..count];
        self.ring.push_timed(before, block)?;
        if !block.is_empty() {
            visit(TimelineStep::Samples(block))?;
        }
        samples.drain(..count);
        Ok(())
    }

    pub fn advance_events(
        &mut self,
        keys_before: Duration,
        mut visit: impl FnMut(TimelineStep<'_, C>) -> SelectionResult<()>,
    ) -> SelectionResult<()> {
        if keys_before < self.keys_before {
            return Err("Обратный ход времени клавиатуры".into());
        }
        self.keys_before = keys_before;
        while let Some(&(at, _)) = self.commands.front() {
            if at >= keys_before || at > self.audio.before {
                break;
            }
            self.push_before(at, &mut visit)?;
            let (_, command) = self.commands.pop_front().unwrap();
            visit(TimelineStep::Boundary(
                command,
                SelectionBoundary {
                    at,
                    window: self.lookback,
                    ring: &mut self.ring,
                },
            ))?;
        }
        self.push_before(keys_before.min(self.audio.before), &mut visit)
    }

    pub fn finish_events(
        mut self,
        at: Duration,
        visit: impl FnMut(TimelineStep<'_, C>) -> SelectionResult<()>,
    ) -> SelectionResult<()> {
        if let Some(last) = self.audio.spans.back() {
            self.audio
                .close_segment(frame_duration(last.frames, self.audio.rate))?;
        }
        self.audio.before = at;
        self.commands.retain(|(when, _)| *when < at);
        self.advance_events(at.max(self.keys_before), visit)
    }
}

impl SelectionSession<Command> {
    fn collect(
        outcomes: &mut Vec<Outcome>,
    ) -> impl FnMut(TimelineStep<'_, Command>) -> SelectionResult<()> {
        |step| {
            if let TimelineStep::Boundary(command, boundary) = step {
                outcomes.push(boundary.apply(command));
            }
            Ok(())
        }
    }

    pub fn advance(&mut self, before: Duration) -> SelectionResult<Vec<Outcome>> {
        let mut outcomes = Vec::new();
        self.advance_events(before, Self::collect(&mut outcomes))?;
        Ok(outcomes)
    }

    pub fn finish(self, at: Duration) -> SelectionResult<Vec<Outcome>> {
        let mut outcomes = Vec::new();
        self.finish_events(at, Self::collect(&mut outcomes))?;
        Ok(outcomes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(rate: u32, channels: usize, seconds: u64) -> SelectionSession {
        SelectionSession::new(rate, channels, Duration::ZERO, Duration::from_secs(seconds)).unwrap()
    }

    fn selected(outcomes: Vec<Outcome>) -> Vec<ManualSelection> {
        outcomes
            .into_iter()
            .filter_map(|outcome| match outcome {
                Outcome::Selected { clip, .. } => Some(clip),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn idle_resolves_hotkeys_without_samples_and_live_pcm_is_emitted_once() {
        let ms = Duration::from_millis;
        let mut session = session(8000, 1, 20);
        session.command(ms(20), Command::Manual).unwrap();
        session.idle(ms(30)).unwrap();
        assert!(matches!(
            &session.advance(ms(30)).unwrap()[..],
            [Outcome::Started]
        ));
        session.packet(ms(50), 0, &[0.25; 80]).unwrap();
        session.command(ms(100), Command::Manual).unwrap();
        session.idle(ms(130)).unwrap();
        let mut played = Vec::new();
        let mut outcomes = Vec::new();
        let mut consume = |step: TimelineStep<'_, Command>| {
            match step {
                TimelineStep::Samples(samples) => {
                    played.extend(samples.iter().map(|s| (s.at, s.value)))
                }
                TimelineStep::Boundary(command, boundary) => outcomes.push(boundary.apply(command)),
            }
            Ok(())
        };
        session.advance_events(ms(150), &mut consume).unwrap();
        session.idle(ms(180)).unwrap();
        session.advance_events(ms(190), &mut consume).unwrap();
        session.packet(ms(200), 80, &[0.5; 80]).unwrap();
        session.finish_events(ms(220), consume).unwrap();
        let clips = selected(outcomes);
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].meeting_window, ms(20)..ms(100));
        assert_eq!(played.len(), 160);
        assert!(
            clips[0]
                .samples
                .iter()
                .map(|s| (s.at, s.value))
                .eq(played[..80].iter().copied())
        );
        assert_eq!(played[0], (ms(50), 0.25));
        assert_eq!(played[80], (ms(200), 0.5));
    }

    #[test]
    fn streaming_boundaries_select_exact_samples_across_a_long_interval_using_only_the_ring() {
        let sec = Duration::from_secs;
        let us = Duration::from_micros;
        let start = us(187);
        let end = sec(75) + us(313);
        let mut timeline = SelectionSession::new(8000, 1, Duration::ZERO, sec(30)).unwrap();
        timeline.command(start, true).unwrap();
        timeline.command(end, false).unwrap();
        let mut active = false;
        let mut count = 0;
        let mut first = None;
        let mut last = None;
        let mut visit = |step: TimelineStep<'_, bool>| {
            match step {
                TimelineStep::Boundary(open, _) => active = open,
                TimelineStep::Samples(samples) if active => {
                    first.get_or_insert(samples[0].at);
                    last = samples.last().map(|sample| sample.at);
                    count += samples.len();
                }
                _ => {}
            }
            Ok(())
        };
        let pcm = vec![0.25; 8000];
        for second in 0..76 {
            timeline.packet(sec(second), second * 8000, &pcm).unwrap();
            timeline
                .advance_events(sec(second + 1), &mut visit)
                .unwrap();
            assert!(!timeline.ring.is_manual_open());
            if let Some(history) = timeline.ring.lookback(sec(second), sec(30)) {
                assert!(history.samples.len() <= 30 * 8000);
            }
        }
        timeline.finish_events(sec(76), visit).unwrap();
        assert_eq!(first, Some(us(250)));
        assert_eq!(last, Some(sec(75) + us(250)));
        assert_eq!(count, 75 * 8000 + 1);
    }

    #[test]
    fn early_idle_does_not_flush_a_packet_before_its_final_frame() {
        let ms = Duration::from_millis;
        let mut session = session(48000, 2, 30);
        session.packet(ms(20), 0, &[0.25; 960]).unwrap();
        session.idle(ms(25)).unwrap();
        session.command(ms(35), Command::Lookback).unwrap();
        assert!(session.advance(ms(40)).unwrap().is_empty());
        session.idle(ms(70)).unwrap();
        let clip = selected(session.advance(ms(70)).unwrap()).pop().unwrap();
        assert_eq!(clip.meeting_window, Duration::ZERO..ms(35));
        assert_eq!(clip.samples.len(), 80);
        assert!(
            clip.samples
                .iter()
                .all(|s| (ms(20)..ms(30)).contains(&s.at))
        );
        assert!(session.packet(ms(65), 480, &[0.25; 960]).is_err());
    }

    fn marker(hz: f64, seconds: f64) -> f32 {
        (std::f64::consts::TAU * hz * seconds).sin() as f32
    }

    fn marker_strength(clip: &ManualSelection, hz: f64) -> f32 {
        clip.samples
            .iter()
            .map(|s| s.value * marker(hz, s.at.as_secs_f64()))
            .sum::<f32>()
            / (SAMPLE_RATE as f32 / 2.)
    }

    #[test]
    fn selected_pcm_contains_the_expected_markers_after_stereo_resampling() {
        let mut timeline = session(48000, 2, 20);
        for second in 0..34 {
            let mut packet = Vec::with_capacity(96000);
            for frame in 0..48000 {
                let t = second as f64 + frame as f64 / 48000.;
                let tone = match second {
                    2 => marker(440., t),
                    26 => marker(880., t),
                    _ => 0.,
                };
                packet.extend([tone, tone * 0.5]);
            }
            timeline
                .packet(Duration::from_secs(second), second * 48000, &packet)
                .unwrap();
        }
        for (at, key) in [
            (1550, Command::Manual),
            (3500, Command::Manual),
            (32000, Command::Lookback),
        ] {
            timeline.command(Duration::from_millis(at), key).unwrap();
        }
        let clips = selected(timeline.finish(Duration::from_secs(34)).unwrap());
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].sample_indices, 12400..28000);
        assert_eq!(clips[1].sample_indices, 96000..256000);
        for (clip, expected, other) in [(&clips[0], 440., 880.), (&clips[1], 880., 440.)] {
            let wanted = marker_strength(clip, expected);
            let unwanted = marker_strength(clip, other);
            println!(
                "PCM {:?}: {expected} Hz = {wanted:.4}, {other} Hz = {unwanted:.4}",
                clip.sample_indices
            );
            assert!((0.73..0.77).contains(&wanted));
            assert!(unwanted.abs() < 0.001);
        }
    }

    #[test]
    fn qpc_packet_anchors_and_delayed_key_delivery_determine_membership() {
        let mut s = session(8000, 1, 30);
        let us = Duration::from_micros;
        s.packet(us(0), 20, &[0.1, 0.2, 0.3, 0.4]).unwrap();
        s.packet(us(520), 24, &[0.5, 0.6, 0.7, 0.8]).unwrap();
        assert!(s.advance(us(130)).unwrap().is_empty());
        s.command(us(130), Command::Manual).unwrap();
        s.command(us(390), Command::Manual).unwrap();
        let clips = selected(s.advance(us(521)).unwrap());
        assert_eq!(clips.len(), 1);
        let clip = &clips[0];
        assert_eq!(clip.meeting_window, us(130)..us(390));
        assert_eq!(clip.sample_indices, 1..3);
        assert_eq!(
            clip.samples
                .iter()
                .map(|s| (s.at, s.value))
                .collect::<Vec<_>>(),
            [(us(130), 0.2), (us(260), 0.3)]
        );
        assert!(s.command(us(520), Command::Manual).is_err());
    }

    #[test]
    fn a_command_waits_for_late_audio_including_the_resampler_tail() {
        let mut s = session(48000, 1, 20);
        let us = Duration::from_micros;
        s.command(us(0), Command::Manual).unwrap();
        s.command(us(200), Command::Manual).unwrap();
        let waiting = s.advance(us(500)).unwrap();
        assert!(matches!(&waiting[..], [Outcome::Started]));
        s.packet(us(0), 0, &[0.5; 12]).unwrap();
        assert!(s.advance(us(501)).unwrap().is_empty());
        let clips = selected(s.finish(us(600)).unwrap());
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].sample_indices, 0..2);
        assert_eq!(clips[0].samples[1].at, us(125));
    }

    #[test]
    fn full_lookback_keeps_a_marker_on_another_sample_grid_at_its_left_edge() {
        let us = Duration::from_micros;
        let mut s = session(8000, 1, 30);
        s.packet(us(50), 0, &[0.75]).unwrap();
        s.packet(us(30_000_000), 1000, &[0.5, 0.25]).unwrap();
        s.command(us(30_000_050), Command::Lookback).unwrap();
        let clips = selected(s.finish(us(31_000_000)).unwrap());
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].meeting_window, us(50)..us(30_000_050));
        assert_eq!(
            clips[0]
                .samples
                .iter()
                .map(|s| (s.at, s.value))
                .collect::<Vec<_>>(),
            [(us(50), 0.75), (us(30_000_000), 0.5)]
        );
    }

    #[test]
    fn a_silent_endpoint_gap_does_not_smear_the_previous_packet_or_fill_missing_time() {
        let mut s = session(8000, 1, 20);
        let us = Duration::from_micros;
        s.packet(us(0), 0, &[0.6, 0.5]).unwrap();
        s.packet(us(1_000_000), 2, &[0.0]).unwrap();
        s.command(us(800_000), Command::Manual).unwrap();
        s.command(us(1_100_000), Command::Manual).unwrap();
        let clips = selected(s.finish(us(2_000_000)).unwrap());
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].sample_indices, 2..3);
        assert_eq!(clips[0].samples[0].at, us(1_000_000));
        assert_eq!(clips[0].samples[0].value, 0.);
    }

    #[test]
    fn cancel_discards_manual_audio_but_preserves_history_and_equal_time_order() {
        let mut s = session(8000, 1, 20);
        let us = Duration::from_micros;
        s.command(us(0), Command::Manual).unwrap();
        s.command(us(260), Command::Cancel).unwrap();
        s.command(us(260), Command::Manual).unwrap();
        s.command(us(490), Command::Manual).unwrap();
        s.command(us(500), Command::Lookback).unwrap();
        s.packet(us(0), 0, &[0.1, 0.2, 0.3, 0.4]).unwrap();
        let outcomes = s.finish(us(510)).unwrap();
        assert!(matches!(
            outcomes.as_slice(),
            [
                Outcome::Started,
                Outcome::Cancelled,
                Outcome::Started,
                Outcome::Selected { .. },
                Outcome::Selected { .. }
            ]
        ));
        let clips = selected(outcomes);
        assert_eq!(clips[0].sample_indices, 3..4);
        assert_eq!(clips[1].sample_indices, 0..4);
    }

    #[test]
    fn uneven_short_44100_hz_packets_keep_the_filter_output_and_do_not_accumulate() {
        let rate = 44_100;
        let mut s = session(rate, 1, 30);
        let pcm: Vec<_> = (0..330_751)
            .map(|i| marker(510., i as f64 / f64::from(rate)))
            .collect();
        let mut reference = Normalizer::new(rate, 1).unwrap();
        let mut expected = reference.push(&pcm).unwrap();
        expected.extend(reference.finish());
        let mut start = 0;
        let mut sizes = [1usize, 8, 17, 128, 243].into_iter().cycle();
        while start < pcm.len() {
            let end = (start + sizes.next().unwrap()).min(pcm.len());
            let at = frame_duration(start as u64, rate);
            s.packet(at, start as u64, &pcm[start..end]).unwrap();
            s.advance(at).unwrap();
            assert!(s.audio.mono.len() < 100);
            assert!(s.audio.spans.len() < 10);
            assert!(s.audio.timed.len() < 100);
            start = end;
        }
        let end = frame_duration(pcm.len() as u64, rate);
        s.command(end, Command::Lookback).unwrap();
        let clips = selected(s.finish(end + Duration::from_millis(1)).unwrap());
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].samples.len(), expected.len());
        for (i, (sample, reference)) in clips[0].samples.iter().zip(expected).enumerate() {
            assert!((sample.value - reference).abs() < 1e-6, "{i}");
            assert!(
                sample.at.abs_diff(frame_duration(i as u64, SAMPLE_RATE))
                    <= Duration::from_nanos(2)
            );
        }
    }

    #[test]
    fn timer_excludes_keys_at_the_deadline_and_does_not_publish_an_open_selection() {
        let mut s = session(8000, 1, 30);
        s.command(Duration::ZERO, Command::Manual).unwrap();
        s.command(Duration::from_millis(1), Command::Manual)
            .unwrap();
        s.packet(Duration::ZERO, 0, &[0.25; 10]).unwrap();
        assert!(matches!(
            s.finish(Duration::from_millis(1)).unwrap().as_slice(),
            [Outcome::Started]
        ));
    }
}
