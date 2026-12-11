use std::collections::{VecDeque, vec_deque};
use std::ops::Range;
use std::time::Duration;

use crate::SAMPLE_RATE;

const HISTORY: Duration = Duration::from_secs(30);
const CAPACITY: usize = HISTORY.as_secs() as usize * SAMPLE_RATE as usize;
const SAMPLE_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / SAMPLE_RATE as u64);

pub struct TimedSample {
    pub at: Duration,
    pub value: f32,
}

pub struct Selection<'a> {
    pub meeting_window: Range<Duration>,
    pub sample_indices: Range<u64>,
    pub samples: vec_deque::Iter<'a, TimedSample>,
}

#[derive(Default)]
pub struct AudioRing {
    samples: VecDeque<TimedSample>,
    active_since: Option<Duration>,
    packet_end: Duration,
    received: u64,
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
        self.active_since = None;
        self.samples.clear();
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
        let rate = u64::from(SAMPLE_RATE);
        let length = Duration::from_secs(count / rate) + SAMPLE_PERIOD * (count % rate) as u32;
        let end = packet_start
            .checked_add(length)
            .ok_or("Packet time overflow")?;
        let received = self
            .received
            .checked_add(count)
            .ok_or("Sample count overflow")?;

        let cutoff = end.saturating_sub(HISTORY);
        let expired = self.samples.partition_point(|sample| sample.at < cutoff);
        self.samples.drain(..expired);
        let tail = &samples[samples.len().saturating_sub(CAPACITY)..];
        let start = end - SAMPLE_PERIOD * tail.len() as u32;
        self.samples
            .extend(tail.iter().enumerate().map(|(index, &value)| TimedSample {
                at: start + SAMPLE_PERIOD * index as u32,
                value,
            }));
        self.packet_end = end;
        self.received = received;
        Ok(())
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
