use std::collections::{VecDeque, vec_deque};
use std::ops::Range;
use std::time::Duration;

use crate::SAMPLE_RATE;

const HISTORY: Duration = Duration::from_secs(30);
#[cfg(test)]
const CAPACITY: usize = HISTORY.as_secs() as usize * SAMPLE_RATE as usize;
const SAMPLE_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / SAMPLE_RATE as u64);

#[derive(Clone)]
pub struct TimedSample {
    pub at: Duration,
    pub value: f32,
}

pub struct Selection<'a> {
    pub meeting_window: Range<Duration>,
    pub sample_indices: Range<u64>,
    pub samples: vec_deque::Iter<'a, TimedSample>,
}

pub struct ManualSelection {
    pub meeting_window: Range<Duration>,
    pub sample_indices: Range<u64>,
    pub samples: Vec<TimedSample>,
}

struct OpenSelection {
    start: Duration,
    samples: Vec<TimedSample>,
}

fn sample_duration(count: u64) -> Duration {
    let rate = u64::from(SAMPLE_RATE);
    Duration::from_secs(count / rate) + SAMPLE_PERIOD * (count % rate) as u32
}

fn timed_samples(start: Duration, samples: &[f32]) -> impl Iterator<Item = TimedSample> {
    samples
        .iter()
        .enumerate()
        .map(move |(index, &value)| TimedSample {
            at: start + sample_duration(index as u64),
            value,
        })
}

#[derive(Default)]
pub struct AudioRing {
    samples: VecDeque<TimedSample>,
    active_since: Option<Duration>,
    packet_end: Duration,
    received: u64,
    manual: Option<OpenSelection>,
    manual_key_held: bool,
}

impl AudioRing {
    pub fn resume(&mut self, at: Duration) -> Result<(), &'static str> {
        if self.active_since.is_some() || at < self.packet_end {
            return Err("Capture must resume after the previous interval");
        }
        self.active_since = Some(at);
        self.packet_end = at;
        Ok(())
    }

    pub fn pause(&mut self) {
        self.cancel_manual();
        self.active_since = None;
        self.samples.clear();
    }

    pub fn stop(&mut self) {
        *self = Self {
            manual_key_held: self.manual_key_held,
            ..Self::default()
        };
    }

    pub fn cancel_manual(&mut self) {
        self.manual = None;
    }

    pub fn is_manual_open(&self) -> bool {
        self.manual.is_some()
    }

    pub fn manual_key_up(&mut self) {
        self.manual_key_held = false;
    }

    pub fn manual_key_down(&mut self, at: Duration) -> Option<ManualSelection> {
        if self.manual_key_held {
            return None;
        }
        self.manual_key_held = true;
        let active_since = self.active_since?;
        if let Some(mut open) = self.manual.take() {
            let first = self.received - open.samples.len() as u64;
            let end = open.samples.partition_point(|sample| sample.at < at);
            open.samples.truncate(end);
            return (end > 0).then_some(ManualSelection {
                meeting_window: open.start..at,
                sample_indices: first..first + end as u64,
                samples: open.samples,
            });
        }
        if at < active_since || at < self.packet_end.saturating_sub(HISTORY) {
            return None;
        }
        let first = self.samples.partition_point(|sample| sample.at < at);
        self.manual = Some(OpenSelection {
            start: at,
            samples: self.samples.range(first..).cloned().collect(),
        });
        None
    }

    pub fn received_samples(&self) -> u64 {
        self.received
    }

    pub fn push(&mut self, packet_start: Duration, samples: &[f32]) -> Result<(), &'static str> {
        if self.active_since.is_none() || packet_start < self.packet_end {
            return Err("Packet is outside the active capture interval or overlaps previous audio");
        }
        if samples.is_empty() {
            return Ok(());
        }
        let count = samples.len() as u64;
        let end = packet_start
            .checked_add(sample_duration(count))
            .ok_or("Packet time overflow")?;
        let received = self
            .received
            .checked_add(count)
            .ok_or("Sample count overflow")?;

        self.append(end, received, timed_samples(packet_start, samples));
        Ok(())
    }

    pub fn push_timed(
        &mut self,
        before: Duration,
        samples: &[TimedSample],
    ) -> Result<(), &'static str> {
        if self.active_since.is_none()
            || before < self.packet_end
            || samples.first().is_some_and(|s| s.at < self.packet_end)
            || samples.last().is_some_and(|s| s.at >= before)
            || samples.windows(2).any(|pair| pair[1].at <= pair[0].at)
        {
            return Err("Timestamped samples are outside the ordered capture interval");
        }
        let received = self
            .received
            .checked_add(samples.len() as u64)
            .ok_or("Sample count overflow")?;
        self.append(before, received, samples.iter().cloned());
        Ok(())
    }

    fn append(&mut self, end: Duration, received: u64, samples: impl Iterator<Item = TimedSample>) {
        let cutoff = end.saturating_sub(HISTORY);
        let expired = self.samples.partition_point(|sample| sample.at < cutoff);
        self.samples.drain(..expired);
        for sample in samples {
            if let Some(open) = &mut self.manual
                && sample.at >= open.start
            {
                open.samples.push(sample.clone());
            }
            if sample.at >= cutoff {
                self.samples.push_back(sample);
            }
        }
        self.packet_end = end;
        self.received = received;
    }

    pub fn lookback(&self, at: Duration, window: Duration) -> Option<Selection<'_>> {
        let start = self
            .active_since?
            .max(at.saturating_sub(window.min(HISTORY)))
            .max(self.packet_end.saturating_sub(HISTORY));
        let first = self.samples.partition_point(|sample| sample.at < start);
        let end = self.samples.partition_point(|sample| sample.at < at);
        if first >= end {
            return None;
        }
        let oldest_index = self.received - self.samples.len() as u64;
        Some(Selection {
            meeting_window: start..at,
            sample_indices: oldest_index + first as u64..oldest_index + end as u64,
            samples: self.samples.range(first..end),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_samples_stay_bounded_when_packets_wrap_or_exceed_the_ring() {
        let mut ring = AudioRing::default();
        ring.resume(Duration::ZERO).unwrap();
        let second = vec![0.0; SAMPLE_RATE as usize];
        for index in 0..90 {
            ring.push(Duration::from_secs(index), &second).unwrap();
            assert!(ring.samples.len() <= CAPACITY);
        }
        assert_eq!(ring.samples.len(), CAPACITY);
        ring.push(Duration::from_secs(90), &vec![0.0; CAPACITY + 1])
            .unwrap();
        assert_eq!(ring.samples.len(), CAPACITY);
        ring.push(Duration::from_secs(180), &[0.0]).unwrap();
        assert_eq!(ring.samples.len(), 1);
    }
}
