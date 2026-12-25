use super::*;

fn counts(nat: &Nat, active: usize, time_wait: usize) {
    // An immutable borrow is part of the snapshot contract.
    assert_eq!(nat.tcp_flow_counts(), TcpFlowCounts { active, time_wait });
    assert_eq!(nat.tcp_flow_counts(), TcpFlowCounts { active, time_wait });
}

#[test]
fn empty_and_failed_admission_have_no_tcp_occupancy() {
    let mock = Mock::default();
    mock.s().refuse_connect = true;
    let mut nat = mock.nat();
    counts(&nat, 0, 0);
    nat.tcp_in(&[2; 6], &[10, 0, 2, 15], &[127, 0, 0, 1], &segment(199, 0, SYN, &[]), 0);
    counts(&nat, 0, 0);
    assert!(nat.tcp.is_empty());
    assert_eq!(nat.tcp_opened, 0);
}

#[test]
fn connecting_snapshot_does_not_consume_ready_or_refused_results() {
    for refused in [false, true] {
        let mock = Mock::default();
        let mut nat = mock.nat();
        nat.tcp_in(&[2; 6], &[10, 0, 2, 15], &[127, 0, 0, 1], &segment(199, 0, SYN, &[]), 7);
        counts(&nat, 1, 0);
        let id = mock.s().next;
        mock.s().states.insert(id, if refused { Connect::Failed(ErrorKind::ConnectionRefused) } else { Connect::Open });
        counts(&nat, 1, 0);
        assert!(nat.tcp[0].state == FlowState::Connecting(id));
        assert_eq!(nat.tcp[0].last_activity_us, 7);
        assert!(nat.tcp[0].unacked.is_empty());
        assert_eq!((nat.tcp_opened, nat.tcp_refused, nat.bytes_to_guest), (0, 0, 0));
        let frames = nat.poll(8);
        assert_eq!(frames.len(), 1);
        if refused {
            assert_eq!(frames[0][47], RST | ACK);
            counts(&nat, 0, 0);
            assert_eq!(nat.tcp_refused, 1);
        } else {
            assert_eq!(frames[0][47], SYN | ACK);
            counts(&nat, 1, 0);
            assert_eq!(nat.tcp_opened, 1);
        }
    }
}

#[test]
fn guest_reset_is_excluded_before_poll_without_pruning() {
    let (socket, _host) = socket_pair();
    let (mut nat, id) = std_nat(StdTcp::Connected(socket));
    let mut c = flow(); c.state = FlowState::Connected(id);
    nat.tcp.push(c);
    counts(&nat, 1, 0);
    nat.tcp_in(&[2; 6], &[10, 0, 2, 15], &[127, 0, 0, 1], &segment(200, 100, RST, &[]), 1);
    counts(&nat, 0, 0);
    assert_eq!(nat.tcp.len(), 1);
    assert_eq!(nat.tcp[0].last_activity_us, 1);
    nat.poll(2);
    assert!(nat.tcp.is_empty());
}

#[test]
fn disconnected_connector_is_active_until_poll_reports_host_abort() {
    let (tx, rx) = channel(); drop(tx);
    let (mut nat, id) = std_nat(StdTcp::Connecting(rx));
    let mut c = flow(); c.state = FlowState::Connecting(id);
    nat.tcp.push(c);
    counts(&nat, 1, 0);
    let frames = nat.poll(1);
    assert_eq!(frames[0][47], RST | ACK);
    counts(&nat, 0, 0);
    assert_eq!(nat.tcp_refused, 1);
}

#[test]
fn mixed_snapshot_counts_states_not_cumulative_statistics() {
    let mut nat = Mock::default().nat();
    for state in [FlowState::Closed, FlowState::TimeWait, FlowState::Connected(1), FlowState::Connecting(2)] {
        let mut c = flow(); c.state = state; nat.tcp.push(c);
    }
    nat.tcp_opened = 100; nat.tcp_refused = 200;
    counts(&nat, 2, 1);
    assert_eq!(nat.tcp.len(), 4);
    assert_eq!((nat.tcp_opened, nat.tcp_refused), (100, 200));
}

#[test]
fn host_io_failure_closes_flow_only_when_polled() {
    let (socket, _host) = socket_pair();
    // Deterministically exercise host write-error/RST without a peer-delivery race.
    socket.shutdown(std::net::Shutdown::Both).unwrap();
    let (mut nat, id) = std_nat(StdTcp::Connected(socket));
    let mut c = flow(); c.state = FlowState::Connected(id);
    c.to_host.extend(b"pending"); nat.tcp.push(c);
    counts(&nat, 1, 0);
    assert_eq!(nat.tcp[0].to_host.len(), 7);
    assert_eq!(nat.bytes_to_host, 0);
    let frames = nat.poll(1);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0][47], RST | ACK);
    counts(&nat, 0, 0);
}

#[test]
fn half_close_unacked_fin_and_final_ack_retry_remain_occupied() {
    let (socket, mut host) = socket_pair();
    let (mut nat, id) = std_nat(StdTcp::Connected(socket));
    let mut c = flow(); c.state = FlowState::Connected(id);
    nat.tcp.push(c);
    nat.tcp_in(&[2; 6], &[10, 0, 2, 15], &[127, 0, 0, 1], &segment(200, 100, ACK | FIN, b"hello"), 0);
    counts(&nat, 1, 0); // guest write is still draining
    nat.poll(1);
    let mut received = Vec::new(); host.read_to_end(&mut received).unwrap();
    assert_eq!(received, b"hello");
    counts(&nat, 1, 0); // guest half closed, host can still reply
    host.shutdown(std::net::Shutdown::Write).unwrap();
    let sent = poll_ready(&mut nat, 2);
    counts(&nat, 1, 0); // both closed, but host FIN unacknowledged
    assert_eq!(nat.poll(RETRANSMIT_US + 2), sent);
    nat.tcp_in(&[2; 6], &[10, 0, 2, 15], &[127, 0, 0, 1], &segment(206, 101, ACK, &[]), RETRANSMIT_US + 3);
    counts(&nat, 1, 0); // only poll enters TimeWait
    nat.poll(RETRANSMIT_US + 4);
    counts(&nat, 0, 1);
    let at = nat.tcp[0].last_activity_us;
    let reply = nat.tcp_in(&[2; 6], &[10, 0, 2, 15], &[127, 0, 0, 1], &segment(205, 101, ACK | FIN, &[]), at);
    assert_eq!(reply.len(), 1);
    counts(&nat, 0, 1);
    assert_eq!(nat.tcp[0].last_activity_us, at);
    nat.poll(at + TIME_WAIT_US - 1);
    counts(&nat, 0, 1);
    nat.poll(at + TIME_WAIT_US);
    counts(&nat, 0, 0);
}

#[test]
fn idle_timeout_requires_poll_and_counts_do_not_refresh_activity() {
    let mut nat = Mock::default().nat();
    let mut c = flow(); c.state = FlowState::Connecting(1); nat.tcp.push(c);
    nat.poll(IDLE_CLOSE_US - 1);
    counts(&nat, 1, 0);
    assert_eq!(nat.tcp[0].last_activity_us, 0);
    nat.poll(IDLE_CLOSE_US);
    counts(&nat, 0, 0);
}

#[test]
#[allow(non_snake_case)]
fn 양쪽이_열린_연결은_121초를_조용히_있어도_받는다() {
    let mock = Mock::default();
    let mut nat = mock.nat();
    let mut c = flow(); c.state = FlowState::Connected(1); nat.tcp.push(c);
    assert!(nat.poll(121_000_000).is_empty());
    counts(&nat, 1, 0);
    mock.s().reads.entry(1).or_default().push_back(b"late".to_vec());
    let sent = nat.poll(121_000_001);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].ends_with(b"late"));
}

/// RFC 5382 REQ-5: 맺어진 TCP 연결의 유휴 시간은 2시간 4분보다 짧으면 안 된다.
#[test]
#[allow(non_snake_case)]
fn 양쪽이_열린_연결은_2시간_4분_동안_조용하면_치운다() {
    const LIMIT: u64 = (2 * 60 + 4) * 60 * 1_000_000;
    let mut nat = Mock::default().nat();
    let mut c = flow(); c.state = FlowState::Connected(1); nat.tcp.push(c);
    nat.poll(LIMIT - 1);
    counts(&nat, 1, 0);
    nat.poll(LIMIT);
    counts(&nat, 0, 0);
}

/// 한쪽만 닫은 연결이 2시간 남으면, 열고 닫기를 되풀이하는 게스트가 표를 채워 새 연결이 막힌다.
#[test]
#[allow(non_snake_case)]
fn 한쪽이_닫았거나_SYN의_답을_기다리는_연결은_2분_뒤에_치운다() {
    let half_closed: [fn(&mut Tcp); 3] = [
        |c| c.host_closed = true,
        |c| c.guest_write = GuestWrite::Closed,
        |c| { c.send(SYN, Vec::new(), 0); },
    ];
    for (i, close) in half_closed.into_iter().enumerate() {
        let mut nat = Mock::default().nat();
        let mut c = flow(); c.state = FlowState::Connected(1); close(&mut c); nat.tcp.push(c);
        nat.poll(IDLE_CLOSE_US - 1);
        assert_eq!(nat.tcp.len(), 1, "{i}");
        nat.poll(IDLE_CLOSE_US);
        assert!(nat.tcp.is_empty(), "{i}");
    }
}

#[test]
#[allow(non_snake_case)]
fn 오래_조용하던_연결을_서버가_닫으면_FIN을_다시_보낼_수_있게_남긴다() {
    let mock = Mock::default();
    let mut nat = mock.nat();
    let mut c = flow(); c.state = FlowState::Connected(1); nat.tcp.push(c);
    mock.s().reads.entry(1).or_default().push_back(Vec::new()); // EOF
    let at = 1_000_000_000;
    let sent = nat.poll(at);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0][47], FIN | ACK);
    counts(&nat, 1, 0);
    assert_eq!(nat.poll(at + RETRANSMIT_US), sent);
}
