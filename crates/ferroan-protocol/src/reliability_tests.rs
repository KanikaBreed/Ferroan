// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reliability window tests. C# `UnackedPacketCollection.GetExpiredPackets`
//! treats a packet as expired once `now - sent >= timeout`; the bounded
//! retry policies are Ferroan's.

use super::*;

const MS: Duration = Duration::from_millis(1);

#[test]
fn sequences_start_at_one_and_wrap() {
    let mut counter = SequenceCounter::default();
    assert_eq!(counter.peek(), 1);
    assert_eq!(counter.take(), 1);
    assert_eq!(counter.take(), 2);
    assert_eq!(counter.peek(), 3);
    let mut counter = SequenceCounter::new(u32::MAX);
    assert_eq!(counter.take(), u32::MAX);
    assert_eq!(counter.take(), 0);
}

#[test]
fn recent_sequences_forget_the_oldest() {
    let mut recent = RecentSequences::default();
    assert!(recent.note(5));
    assert!(!recent.note(5));
    assert!(recent.contains(5));
    for sequence in 1000..1000 + DEDUPE_WINDOW as u32 {
        assert!(recent.note(sequence));
    }
    // 5 was the oldest of DEDUPE_WINDOW + 1 entries.
    assert!(!recent.contains(5));
    assert!(recent.contains(1000));
    assert!(recent.note(5));
    assert!(!recent.contains(1000));
}

#[test]
fn the_window_refuses_a_new_sequence_when_full() {
    let now = Instant::now();
    let mut window = ReliableWindow::default();
    for sequence in 0..MAX_UNACKED as u32 {
        window.insert(sequence, (), now, Resend::DEFAULT).unwrap();
    }
    assert_eq!(
        window.insert(9999, (), now, Resend::DEFAULT),
        Err(WindowFull { count: MAX_UNACKED })
    );
    // Replacing a waiting sequence is allowed and restarts its count.
    window.commit_resend(3, now);
    assert_eq!(window.retry_count(3), Some(1));
    window.insert(3, (), now, Resend::DEFAULT).unwrap();
    assert_eq!(window.retry_count(3), Some(0));
    window.acknowledge([1, 2, 77_777]);
    assert_eq!(window.len(), MAX_UNACKED - 2);
    assert!(!window.contains(1));
    assert_eq!(window.oldest_or(42), 0);
    assert_eq!(
        WindowFull { count: 3 }.to_string(),
        "reliable window is full (3 unacked)"
    );
}

#[test]
fn a_packet_is_due_at_its_timeout_and_dropped_after_its_retries() {
    let start = Instant::now();
    let rto = Duration::from_millis(500);
    let mut window = ReliableWindow::default();
    window.insert(10, "a", start, Resend::DEFAULT).unwrap();
    window
        .insert(11, "b", start, Resend::LOGIN_USE_CIRCUIT_CODE)
        .unwrap();
    assert_eq!(window.time_until_due(start, rto), rto);
    assert!(window.poll(start + rto - MS, rto).resend.is_empty());

    // DEFAULT follows the caller's timeout; the login policy waits 5 s.
    let mut now = start + rto;
    let batch = window.poll(now, rto);
    assert_eq!(batch.resend, [(10, "a")]);
    assert_eq!(window.retry_count(10), Some(1));
    for retry in 2..=Resend::DEFAULT.max_retries {
        now += rto;
        assert_eq!(window.poll(now, rto).resend, [(10, "a")]);
        assert_eq!(window.retry_count(10), Some(retry));
    }
    // The next expiry after the last resend drops it.
    now += rto;
    let batch = window.poll(now, rto);
    assert!(batch.resend.is_empty());
    assert_eq!(batch.dropped, [10]);
    assert!(!window.contains(10));

    let login = Resend::LOGIN_USE_CIRCUIT_CODE.timeout.unwrap();
    assert_eq!(window.time_until_due(now, rto), start + login - now);
    let batch = window.poll(start + login, rto);
    assert_eq!(batch.resend, [(11, "b")]);
}

#[test]
fn uncommitted_polls_keep_the_count_until_a_send_is_committed() {
    let start = Instant::now();
    let rto = Duration::from_millis(100);
    let mut window = ReliableWindow::default();
    for sequence in [30, 10, 20] {
        window
            .insert(sequence, sequence * 2, start, Resend::DEFAULT)
            .unwrap();
    }
    let due = window.poll_uncommitted(start + rto, rto);
    assert_eq!(due.due, [10, 20, 30]);
    assert!(due.dropped.is_empty());
    assert_eq!(window.payload(20), Some(&40));
    // Nothing was committed: still due, count unchanged.
    assert_eq!(window.poll_uncommitted(start + rto, rto).due, [10, 20, 30]);
    assert_eq!(window.retry_count(10), Some(0));
    window.commit_resend(10, start + rto);
    assert_eq!(window.retry_count(10), Some(1));
    assert_eq!(window.poll_uncommitted(start + rto, rto).due, [20, 30]);
    assert_eq!(window.time_until_due(start + rto, rto), Duration::ZERO);
}

#[test]
fn until_ack_packets_stay_and_their_count_saturates() {
    let start = Instant::now();
    let rto = Duration::from_millis(10);
    let mut window = ReliableWindow::default();
    window.insert_until_ack(1, (), start).unwrap();
    let mut now = start;
    for _ in 0..300 {
        now += rto;
        let due = window.poll_uncommitted(now, rto);
        assert_eq!(due.due, [1]);
        assert!(due.dropped.is_empty());
        window.commit_resend(1, now);
    }
    assert_eq!(window.retry_count(1), Some(u8::MAX));
    window.acknowledge([1]);
    assert!(window.is_empty());
}

#[test]
fn an_empty_window_is_never_due() {
    let window: ReliableWindow<()> = ReliableWindow::default();
    assert_eq!(
        window.time_until_due(Instant::now(), Duration::from_secs(1)),
        Duration::MAX
    );
    assert_eq!(window.oldest_or(7), 7);
}
