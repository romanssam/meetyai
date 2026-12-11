use std::time::Duration;

use meetyai::SAMPLE_RATE;
use meetyai::ring::AudioRing;

const RATE: usize = SAMPLE_RATE as usize;

fn sample_time(index: usize) -> Duration {
    Duration::from_micros(index as u64 * 125)
}

fn send_counter(ring: &mut AudioRing, start: usize, end: usize) {
    for first in (start..end).step_by(733) {
        let packet: Vec<_> = (first..(first + 733).min(end)).map(|i| i as f32).collect();
        ring.push(sample_time(first), &packet).unwrap();
    }
}

fn assert_counter(ring: &AudioRing, at: Duration, seconds: u64, first: usize, end: usize) {
    let selection = ring.lookback(at, Duration::from_secs(seconds)).unwrap();
    assert_eq!(selection.sample_indices, first as u64..end as u64);
    assert_eq!(selection.samples.len(), end - first);
    for (sample, index) in selection.samples.zip(first..end) {
        assert_eq!(sample.at, sample_time(index));
        assert_eq!(sample.value, index as f32);
    }
}

#[test]
fn twelve_and_forty_seconds_select_exactly_the_available_twenty_or_thirty() {
    let mut ring = AudioRing::default();
    ring.resume(Duration::ZERO).unwrap();
    send_counter(&mut ring, 0, 12 * RATE);
    for window in [20, 30] {
        assert_counter(&ring, Duration::from_secs(12), window, 0, 12 * RATE);
    }
    send_counter(&mut ring, 12 * RATE, 40 * RATE);
    for window in [20, 30] {
        let first = (40 - window as usize) * RATE;
        assert_counter(&ring, Duration::from_secs(40), window, first, 40 * RATE);
    }
    assert_eq!(ring.received_samples(), 320_000);
}

#[test]
fn both_edges_can_fall_inside_packets_and_between_sample_instants() {
    let mut ring = AudioRing::default();
    ring.resume(Duration::ZERO).unwrap();
    send_counter(&mut ring, 0, 25 * RATE);
    let at = sample_time(24 * RATE + 37);
    assert_counter(&ring, at, 20, 4 * RATE + 37, 24 * RATE + 37);
    assert_counter(
        &ring,
        at + Duration::from_nanos(1),
        20,
        4 * RATE + 38,
        24 * RATE + 38,
    );
}

#[test]
fn missing_packets_advance_meeting_time_only_and_received_zeros_are_preserved() {
    let mut ring = AudioRing::default();
    let second = Duration::from_secs;
    ring.resume(second(5)).unwrap();
    ring.push(second(5), &[0.75, 0.5]).unwrap();
    ring.push(second(24), &[0.0, 0.0]).unwrap();
    let both = ring.lookback(second(25), second(20)).unwrap();
    assert_eq!(both.meeting_window, second(5)..second(25));
    assert_eq!(both.sample_indices, 0..4);
    let samples: Vec<_> = both.samples.map(|s| (s.at, s.value)).collect();
    assert_eq!(
        samples,
        [
            (second(5), 0.75),
            (second(5) + sample_time(1), 0.5),
            (second(24), 0.0),
            (second(24) + sample_time(1), 0.0),
        ]
    );
    let only_zeros = ring.lookback(second(30), second(20)).unwrap();
    assert_eq!(only_zeros.sample_indices, 2..4);
    assert!(
        only_zeros
            .samples
            .into_iter()
            .all(|sample| sample.value == 0.0)
    );
    assert!(ring.lookback(second(55), second(30)).is_none());
    assert_eq!(ring.received_samples(), 4);
    ring.push(second(55), &[0.25]).unwrap();
    assert_eq!(
        ring.lookback(second(56), second(30))
            .unwrap()
            .sample_indices,
        4..5
    );
}

#[test]
fn pausing_discards_audio_and_resume_starts_a_new_window_in_the_same_meeting() {
    let mut ring = AudioRing::default();
    let second = Duration::from_secs;
    assert!(ring.lookback(second(1), second(30)).is_none());
    assert!(ring.push(second(1), &[0.5]).is_err());
    ring.resume(second(3)).unwrap();
    ring.push(second(3), &[0.25, 0.5]).unwrap();
    ring.pause();
    assert!(ring.lookback(second(4), second(30)).is_none());
    assert!(ring.push(second(4), &[0.0]).is_err());
    ring.resume(second(6)).unwrap();
    assert!(ring.lookback(second(7), second(30)).is_none());
    ring.push(second(7), &[0.75]).unwrap();
    let selection = ring.lookback(second(8), second(30)).unwrap();
    assert_eq!(selection.meeting_window, second(6)..second(8));
    assert_eq!(selection.sample_indices, 2..3);
    assert_eq!(
        selection
            .samples
            .map(|sample| sample.value)
            .collect::<Vec<_>>(),
        [0.75]
    );
}

#[test]
fn one_oversized_packet_keeps_only_its_tail() {
    let mut ring = AudioRing::default();
    ring.resume(Duration::ZERO).unwrap();
    let packet: Vec<_> = (0..40 * RATE).map(|i| i as f32).collect();
    ring.push(Duration::ZERO, &packet).unwrap();
    assert_counter(&ring, Duration::from_secs(40), 30, 10 * RATE, 40 * RATE);
    assert!(
        ring.lookback(Duration::from_secs(10), Duration::from_secs(30))
            .is_none()
    );
}

#[test]
fn rejected_packets_leave_the_previous_audio_and_counter_intact() {
    let mut ring = AudioRing::default();
    ring.resume(Duration::ZERO).unwrap();
    ring.push(Duration::ZERO, &[0.0, 1.0]).unwrap();
    assert!(ring.push(sample_time(1), &[2.0]).is_err());
    assert!(ring.push(Duration::MAX, &[2.0]).is_err());
    ring.push(sample_time(2), &[]).unwrap();
    assert_eq!(ring.received_samples(), 2);
    assert_counter(&ring, sample_time(2), 20, 0, 2);
}

#[test]
fn manual_keeps_the_whole_counter_from_two_to_thirty_nine_seconds() {
    let mut ring = AudioRing::default();
    let second = Duration::from_secs;
    ring.resume(Duration::ZERO).unwrap();
    send_counter(&mut ring, 0, 2 * RATE);
    assert!(ring.manual_key_down(second(2)).is_none());
    send_counter(&mut ring, 2 * RATE, 20 * RATE);
    assert!(ring.manual_key_down(second(20)).is_none());
    ring.manual_key_up();
    send_counter(&mut ring, 20 * RATE, 39 * RATE);
    assert_counter(&ring, second(39), 30, 9 * RATE, 39 * RATE);
    let selected = ring.manual_key_down(second(39)).unwrap();
    assert_eq!(selected.meeting_window, second(2)..second(39));
    assert_eq!(selected.sample_indices, 16_000..312_000);
    assert_eq!(selected.samples.len(), 296_000);
    for (i, sample) in (16_000..312_000).zip(selected.samples) {
        assert_eq!((sample.at, sample.value), (sample_time(i), i as f32));
    }
    assert!(ring.manual_key_down(second(39)).is_none());
    ring.manual_key_up();
    assert!(ring.manual_key_down(second(39)).is_none());
}

#[test]
fn manual_fast_presses_select_one_sample_and_zero_time_selects_nothing() {
    let mut ring = AudioRing::default();
    ring.resume(Duration::ZERO).unwrap();
    send_counter(&mut ring, 0, 4);
    let start = sample_time(1) + Duration::from_nanos(1);
    assert!(ring.manual_key_down(start).is_none());
    ring.manual_key_up();
    assert!(ring.manual_key_down(start).is_none());
    ring.manual_key_up();
    assert!(ring.manual_key_down(start).is_none());
    ring.manual_key_up();
    let selected = ring.manual_key_down(sample_time(3)).unwrap();
    assert_eq!(selected.meeting_window, start..sample_time(3));
    assert_eq!(selected.sample_indices, 2..3);
    assert_eq!(selected.samples.len(), 1);
    assert_eq!(selected.samples[0].value, 2.0);
}

#[test]
fn manual_packet_crossing_both_presses_counts_only_received_samples_in_the_window() {
    let mut ring = AudioRing::default();
    ring.resume(Duration::ZERO).unwrap();
    let start = sample_time(2);
    assert!(ring.manual_key_down(start).is_none());
    ring.manual_key_up();
    let packet: Vec<_> = (0..40 * RATE).map(|i| i as f32).collect();
    ring.push(Duration::ZERO, &packet).unwrap();
    let selected = ring.manual_key_down(Duration::from_secs(39)).unwrap();
    assert_eq!(selected.sample_indices, 2..312_000);
    assert_eq!(selected.samples.len(), 311_998);
    assert_eq!(selected.samples[0].value, 2.0);
    assert_eq!(selected.samples.last().unwrap().value, 311_999.0);
}

#[test]
fn manual_packet_gap_advances_only_meeting_time_and_zero_values_are_audio() {
    let mut ring = AudioRing::default();
    let second = Duration::from_secs;
    ring.resume(Duration::ZERO).unwrap();
    send_counter(&mut ring, 0, 2);
    assert!(ring.manual_key_down(second(1)).is_none());
    ring.manual_key_up();
    assert!(ring.manual_key_down(second(2)).is_none());
    ring.manual_key_up();
    assert!(ring.manual_key_down(second(3)).is_none());
    ring.manual_key_up();
    ring.push(second(4), &[0.5]).unwrap();
    assert!(ring.push(second(4), &[0.75]).is_err());
    ring.push(second(40), &[0.0]).unwrap();
    let selected = ring.manual_key_down(second(41)).unwrap();
    assert_eq!(selected.meeting_window, second(3)..second(41));
    assert_eq!(selected.sample_indices, 2..4);
    assert_eq!(ring.received_samples(), 4);
    let pairs: Vec<_> = selected.samples.iter().map(|s| (s.at, s.value)).collect();
    assert_eq!(pairs, [(second(4), 0.5), (second(40), 0.0)]);
}

#[test]
fn manual_cancel_discards_the_open_fragment_and_leaves_lookback_available() {
    let mut ring = AudioRing::default();
    ring.resume(Duration::ZERO).unwrap();
    assert!(ring.manual_key_down(Duration::ZERO).is_none());
    send_counter(&mut ring, 0, 4);
    ring.cancel_manual();
    assert!(ring.manual_key_down(sample_time(4)).is_none());
    ring.manual_key_up();
    send_counter(&mut ring, 4, 6);
    assert_counter(&ring, sample_time(6), 30, 0, 6);
    assert!(ring.manual_key_down(sample_time(6)).is_none());
    ring.manual_key_up();
    send_counter(&mut ring, 6, 8);
    let fresh = ring.manual_key_down(sample_time(8)).unwrap();
    assert_eq!(fresh.sample_indices, 6..8);
    assert_eq!(
        fresh.samples.iter().map(|s| s.value).collect::<Vec<_>>(),
        [6.0, 7.0]
    );
}

#[test]
fn manual_stop_disables_input_and_the_next_meeting_has_no_old_selection() {
    let mut ring = AudioRing::default();
    assert!(ring.manual_key_down(Duration::ZERO).is_none());
    ring.resume(Duration::ZERO).unwrap();
    assert!(ring.manual_key_down(Duration::ZERO).is_none());
    ring.manual_key_up();
    assert!(ring.manual_key_down(Duration::ZERO).is_none());
    send_counter(&mut ring, 0, 4);
    ring.stop();
    assert!(
        ring.lookback(sample_time(4), Duration::from_secs(30))
            .is_none()
    );
    assert!(ring.push(sample_time(4), &[5.0]).is_err());
    assert_eq!(ring.received_samples(), 0);
    ring.resume(Duration::ZERO).unwrap();
    ring.push(Duration::ZERO, &[8.0]).unwrap();
    assert!(ring.manual_key_down(sample_time(1)).is_none());
    ring.manual_key_up();
    assert!(ring.manual_key_down(sample_time(1)).is_none());
    ring.manual_key_up();
    ring.push(sample_time(1), &[9.0]).unwrap();
    let fresh = ring.manual_key_down(sample_time(2)).unwrap();
    assert_eq!(fresh.sample_indices, 1..2);
    assert_eq!(fresh.samples.len(), 1);
    assert_eq!(fresh.samples[0].value, 9.0);
}

#[test]
fn manual_pause_drops_the_selection_but_keeps_meeting_indices() {
    let mut ring = AudioRing::default();
    ring.resume(Duration::ZERO).unwrap();
    assert!(ring.manual_key_down(Duration::ZERO).is_none());
    ring.manual_key_up();
    send_counter(&mut ring, 0, 3);
    ring.pause();
    assert!(ring.manual_key_down(sample_time(3)).is_none());
    ring.manual_key_up();
    ring.resume(sample_time(5)).unwrap();
    assert!(ring.manual_key_down(sample_time(5)).is_none());
    ring.manual_key_up();
    ring.push(sample_time(5), &[12.0]).unwrap();
    let fresh = ring.manual_key_down(sample_time(6)).unwrap();
    assert_eq!(fresh.sample_indices, 3..4);
    assert_eq!(fresh.samples.len(), 1);
    assert_eq!(fresh.samples[0].value, 12.0);
}
