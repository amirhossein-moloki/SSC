//! End-to-end mock evidence for Remote Gamepad: protocol wire round-trips,
//! Host state machine, mock virtual-device backend, and mock viewer capture.
//!
//! This exercises no Windows driver, helper, or certificate. A PASS here proves
//! the protocol and state machine only; it is not device-visibility evidence.

use std::time::{Duration, Instant};

use ssc_core::gamepad::{
    CapturedController, GamepadInput, GamepadSessionState, MappingConfig, PreferredSlot, BUTTON_A,
    BUTTON_B, GAMEPAD_PROTOCOL_VERSION,
};
use ssc_core::protocol::{
    decode, encode, GamepadApproval, GamepadDecision, GamepadDisconnect, GamepadRequest,
    GamepadState, Message,
};
use ssc_gamepad::{
    GamepadSource, HostGamepad, MockBackend, MockCall, MockFaults, MockGamepadSource,
    UpdateCoalescer, GAMEPAD_WATCHDOG_TIMEOUT,
};

fn viewer_request() -> GamepadRequest {
    GamepadRequest {
        protocol_version: GAMEPAD_PROTOCOL_VERSION,
        controller_name: "Xbox-compatible controller".into(),
        controller_id: 0,
        vendor_id: 0,
        product_id: 0,
        preferred_slot: PreferredSlot::Auto,
    }
}

fn state(seq: u32, timestamp_us: u64, input: GamepadInput) -> GamepadState {
    GamepadState {
        protocol_version: GAMEPAD_PROTOCOL_VERSION,
        seq,
        timestamp_us,
        buttons: input.buttons,
        left_trigger: input.left_trigger,
        right_trigger: input.right_trigger,
        left_stick_x: input.left_stick_x,
        left_stick_y: input.left_stick_y,
        right_stick_x: input.right_stick_x,
        right_stick_y: input.right_stick_y,
    }
}

fn wire(message: Message) -> Message {
    let bytes = encode(&message).expect("encode gamepad message");
    assert_eq!(bytes.len(), bytes.len().max(5));
    let (decoded, consumed) = decode(&bytes).expect("decode gamepad message");
    assert_eq!(consumed, bytes.len());
    decoded
}

#[test]
fn gamepad_messages_roundtrip_on_the_wire_with_stable_ids() {
    let messages = [
        (19u8, Message::GamepadRequest(viewer_request())),
        (
            20,
            Message::GamepadApproval(GamepadApproval {
                protocol_version: GAMEPAD_PROTOCOL_VERSION,
                decision: GamepadDecision::Approve,
                reason: "approved by host".into(),
            }),
        ),
        (
            21,
            Message::GamepadState(state(
                7,
                123,
                GamepadInput {
                    buttons: BUTTON_A | BUTTON_B,
                    ..GamepadInput::neutral()
                },
            )),
        ),
        (
            22,
            Message::GamepadDisconnect(GamepadDisconnect {
                protocol_version: GAMEPAD_PROTOCOL_VERSION,
                by_host: false,
                reason: "viewer session ended".into(),
            }),
        ),
    ];
    for (id, message) in messages {
        let bytes = encode(&message).expect("encode");
        assert_eq!(bytes[4], id, "stable message type id");
        assert_eq!(wire(message.clone()), message);
    }
}

#[test]
fn mock_host_end_to_end_request_approval_stream_pause_resume_reset_teardown() {
    let (backend, handle) = MockBackend::new();
    let mut host = HostGamepad::new(Box::new(backend));
    host.start_session(true);
    host.set_enabled(true);
    assert_eq!(host.snapshot().state, GamepadSessionState::Disconnected);
    host.drain_outbox();

    // Viewer request over the wire reaches WaitingForHostApproval only.
    let request = match wire(Message::GamepadRequest(viewer_request())) {
        Message::GamepadRequest(request) => request,
        other => panic!("unexpected decoded message: {other:?}"),
    };
    let now = Instant::now();
    host.handle_request(&request, now);
    assert_eq!(
        host.snapshot().state,
        GamepadSessionState::WaitingForHostApproval
    );
    assert!(!handle.is_created(), "no virtual device before approval");
    let outbox = host.drain_outbox();
    assert!(outbox
        .iter()
        .any(|m| matches!(m, Message::GamepadStatus(s) if s.state == GamepadSessionState::WaitingForHostApproval)));

    // Host approval creates the mock device and emits Approval + Status.
    host.approve(now + Duration::from_millis(1))
        .expect("approve");
    assert!(handle.is_created());
    let outbox = host.drain_outbox();
    assert!(outbox.iter().any(|m| matches!(
        m,
        Message::GamepadApproval(a) if a.decision == GamepadDecision::Approve
    )));
    assert!(outbox.iter().any(|m| matches!(
        m,
        Message::GamepadStatus(s) if s.state == GamepadSessionState::Connected
    )));

    // First valid state over the wire activates the controller.
    let pressed = GamepadInput {
        buttons: BUTTON_A,
        right_trigger: 0.75,
        left_stick_x: -0.5,
        ..GamepadInput::neutral()
    };
    let first = match wire(Message::GamepadState(state(0, 1_000, pressed))) {
        Message::GamepadState(state) => state,
        other => panic!("unexpected decoded message: {other:?}"),
    };
    host.handle_state(&first, now + Duration::from_millis(20));
    assert_eq!(host.snapshot().state, GamepadSessionState::Active);
    assert_eq!(handle.current_input().buttons, BUTTON_A);
    assert_eq!(handle.current_input().right_trigger, 0.75);

    // Pause neutralizes the device and drops updates while paused.
    host.pause(now + Duration::from_millis(30)).expect("pause");
    assert!(host.snapshot().paused);
    assert!(handle.current_input().is_neutral());
    let before = handle.snapshot().calls.len();
    host.handle_state(&state(1, 20_000, pressed), now + Duration::from_millis(40));
    assert_eq!(
        handle.snapshot().calls.len(),
        before,
        "paused updates are not submitted"
    );
    host.drain_outbox();

    // Resume waits for a neutral update before accepting buttons again.
    host.resume(now + Duration::from_millis(50))
        .expect("resume");
    assert!(host.snapshot().await_neutral);
    host.handle_state(&state(2, 30_000, pressed), now + Duration::from_millis(60));
    assert!(host.snapshot().await_neutral);
    host.handle_state(
        &state(3, 40_000, GamepadInput::neutral()),
        now + Duration::from_millis(70),
    );
    assert!(!host.snapshot().await_neutral);
    host.handle_state(&state(4, 50_000, pressed), now + Duration::from_millis(80));
    assert_eq!(handle.current_input().buttons, BUTTON_A);

    // Host reset releases the device state and also waits for neutral.
    host.reset(now + Duration::from_millis(90)).expect("reset");
    assert!(handle.current_input().is_neutral());
    assert!(host.snapshot().await_neutral);

    // Session teardown always neutralizes and destroys the mock device.
    host.teardown_session();
    assert!(!handle.is_created());
    assert!(handle
        .calls()
        .iter()
        .any(|call| matches!(call, MockCall::Destroy)));
    assert!(host.snapshot().counters.approvals >= 1);
    assert!(host.snapshot().counters.host_resets >= 1);
}

#[test]
fn mock_watchdog_and_viewer_disconnect_release_through_wire() {
    let (backend, handle) = MockBackend::new();
    let mut host = HostGamepad::new(Box::new(backend));
    host.start_session(true);
    host.set_enabled(true);
    host.drain_outbox();
    let now = Instant::now();
    host.handle_request(&viewer_request(), now);
    host.approve(now + Duration::from_millis(1))
        .expect("approve");
    host.handle_state(
        &state(
            0,
            0,
            GamepadInput {
                buttons: BUTTON_B,
                ..GamepadInput::neutral()
            },
        ),
        now + Duration::from_millis(10),
    );
    assert_eq!(handle.current_input().buttons, BUTTON_B);
    host.drain_outbox();

    // No state arrives for the watchdog window: device is neutralized/destroyed
    // and the host emits Reset + Disconnect + Status for the viewer.
    host.tick(
        now + Duration::from_millis(10) + GAMEPAD_WATCHDOG_TIMEOUT + Duration::from_millis(1),
    );
    assert!(!handle.is_created());
    let outbox = host.drain_outbox();
    assert!(outbox
        .iter()
        .any(|m| matches!(m, Message::GamepadDisconnect(d) if d.by_host)));
    assert!(outbox
        .iter()
        .any(|m| matches!(m, Message::GamepadApproval(a) if a.decision == GamepadDecision::Reset)));
    assert!(host.snapshot().counters.watchdog_resets >= 1);

    // A second controller can be requested, approved, then released by the
    // viewer's GamepadDisconnect message after wire decode.
    host.handle_request(&viewer_request(), now + Duration::from_secs(2));
    host.approve(now + Duration::from_secs(2)).expect("approve");
    assert!(handle.is_created());
    let disconnect = match wire(Message::GamepadDisconnect(GamepadDisconnect {
        protocol_version: GAMEPAD_PROTOCOL_VERSION,
        by_host: false,
        reason: "controller removed".into(),
    })) {
        Message::GamepadDisconnect(disconnect) => disconnect,
        other => panic!("unexpected decoded message: {other:?}"),
    };
    host.handle_disconnect(&disconnect, now + Duration::from_secs(3));
    assert!(!handle.is_created());
    assert!(handle.current_input().is_neutral());
}

#[test]
fn mock_viewer_capture_coalesces_maps_and_rejects_bad_or_stale_wire_states() {
    let (backend, handle) = MockBackend::new();
    let mut host = HostGamepad::new(Box::new(backend));
    host.start_session(true);
    host.set_enabled(true);
    host.drain_outbox();
    let now = Instant::now();
    host.handle_request(&viewer_request(), now);
    host.approve(now + Duration::from_millis(1))
        .expect("approve");
    host.drain_outbox();

    // Scripted viewer capture: controller attached, duplicate reading, then
    // controller removed. Only the mapped, deduplicated update is sent.
    let raw = GamepadInput {
        buttons: BUTTON_A,
        left_trigger: 0.02,
        left_stick_x: 0.05,
        ..GamepadInput::neutral()
    };
    let controller = CapturedController {
        controller_id: 0,
        name: "Xbox-compatible controller".into(),
        vendor_id: 0,
        product_id: 0,
        raw,
    };
    let mut source = MockGamepadSource::new();
    source.push_controller(controller.clone());
    source.push_controller(controller);
    source.push_none();

    let mapping = MappingConfig::default();
    let mut coalescer = UpdateCoalescer::new(Duration::from_millis(8));
    let t0 = Instant::now();
    let mut sent = Vec::new();
    for step in 0..2u32 {
        let captured = source
            .capture()
            .expect("mock capture")
            .expect("controller attached");
        let mapped = mapping.map(captured.raw);
        assert_eq!(mapped.left_trigger, 0.0, "below threshold snaps to 0");
        assert_eq!(
            (mapped.left_stick_x, mapped.left_stick_y),
            (0.0, 0.0),
            "inside deadzone snaps to centre"
        );
        if coalescer.should_send(t0 + Duration::from_millis(u64::from(step) * 4), mapped) {
            let seq = sent.len() as u32;
            sent.push(state(seq, u64::from(step) * 4_000, mapped));
        }
    }
    assert!(source.capture().expect("mock capture").is_none());
    assert_eq!(sent.len(), 1, "duplicate reading coalesced");

    let first = match wire(Message::GamepadState(sent[0])) {
        Message::GamepadState(s) => s,
        other => panic!("unexpected decoded message: {other:?}"),
    };
    host.handle_state(&first, now + Duration::from_millis(10));
    assert_eq!(handle.current_input().buttons, BUTTON_A);

    // Strict trust boundary: schema mismatch, unknown button bit, and
    // non-finite values are rejected without touching the backend.
    let before = handle.snapshot().calls.len();
    host.handle_state(
        &GamepadState {
            protocol_version: GAMEPAD_PROTOCOL_VERSION + 1,
            ..first
        },
        now + Duration::from_millis(20),
    );
    host.handle_state(
        &GamepadState {
            seq: 1,
            buttons: 1 << 30,
            ..first
        },
        now + Duration::from_millis(30),
    );
    host.handle_state(
        &GamepadState {
            seq: 2,
            left_trigger: f32::NAN,
            ..first
        },
        now + Duration::from_millis(40),
    );
    assert_eq!(handle.snapshot().calls.len(), before);
    let counters = host.snapshot().counters;
    assert!(counters.updates_invalid >= 3, "{counters:?}");
    assert_eq!(counters.updates_accepted, 1, "{counters:?}");

    // Controller removal notice releases the device on the host.
    let disconnect = match wire(Message::GamepadDisconnect(GamepadDisconnect {
        protocol_version: GAMEPAD_PROTOCOL_VERSION,
        by_host: false,
        reason: "controller removed".into(),
    })) {
        Message::GamepadDisconnect(d) => d,
        other => panic!("unexpected decoded message: {other:?}"),
    };
    host.handle_disconnect(&disconnect, now + Duration::from_millis(50));
    assert!(!handle.is_created());
}

#[test]
fn steady_held_input_heartbeat_keeps_host_from_watchdog_release() {
    let (backend, handle) = MockBackend::new();
    let mut host = HostGamepad::new(Box::new(backend));
    host.start_session(true);
    host.set_enabled(true);
    host.drain_outbox();
    let now = Instant::now();
    host.handle_request(&viewer_request(), now);
    host.approve(now).expect("approve");
    host.drain_outbox();

    let held = GamepadInput {
        buttons: BUTTON_A,
        ..GamepadInput::neutral()
    };
    let mut coalescer = UpdateCoalescer::default_target();
    let mut seq = 0u32;
    let mut sent = 0u32;
    for step in 0..=175u64 {
        let elapsed = Duration::from_millis(step * 4);
        host.tick(now + elapsed);
        if coalescer.should_send(now + elapsed, held) {
            host.handle_state(&state(seq, step * 4_000, held), now + elapsed);
            seq += 1;
            sent += 1;
        }
    }
    assert!(
        (3..=4).contains(&sent),
        "heartbeat resends ~every 250 ms, got {sent}"
    );
    let snap = host.snapshot();
    assert_eq!(snap.counters.watchdog_resets, 0, "{:?}", snap.counters);
    assert_eq!(snap.state, GamepadSessionState::Active);
    assert!(handle.is_created());
    assert_eq!(handle.current_input().buttons, BUTTON_A);
}

#[test]
fn reconnect_releases_old_device_and_never_replays_prior_input() {
    let (backend, handle) = MockBackend::new();
    let mut host = HostGamepad::new(Box::new(backend));
    host.start_session(true);
    host.set_enabled(true);
    let now = Instant::now();
    host.handle_request(&viewer_request(), now);
    host.approve(now).expect("approve");
    let pressed = GamepadInput {
        buttons: BUTTON_A,
        ..GamepadInput::neutral()
    };
    host.handle_state(&state(5, 50_000, pressed), now + Duration::from_millis(10));
    assert_eq!(handle.current_input().buttons, BUTTON_A);

    // Same authenticated session: viewer disconnect releases the old device.
    host.handle_disconnect(
        &GamepadDisconnect {
            protocol_version: GAMEPAD_PROTOCOL_VERSION,
            by_host: false,
            reason: "controller removed".into(),
        },
        now + Duration::from_millis(15),
    );
    assert!(!handle.is_created());
    assert!(handle.current_input().is_neutral());
    let creates_before = handle
        .calls()
        .iter()
        .filter(|call| matches!(call, MockCall::Create(_)))
        .count();

    // An old state arriving before the next approval is ignored.
    host.handle_state(&state(5, 51_000, pressed), now + Duration::from_millis(20));
    assert_eq!(host.snapshot().counters.updates_before_approval, 1);

    let fresh_now = now + Duration::from_millis(30);
    host.handle_request(&viewer_request(), fresh_now);
    host.approve(fresh_now).expect("approve new controller");
    let calls_after_create = handle.calls();
    let creates_after = calls_after_create
        .iter()
        .filter(|call| matches!(call, MockCall::Create(_)))
        .count();
    assert_eq!(creates_after, creates_before + 1);
    assert_eq!(
        handle.snapshot().calls.last(),
        Some(&MockCall::Create(
            handle.snapshot().device.clone().expect("device")
        ))
    );
    assert!(
        !calls_after_create
            .iter()
            .skip(calls_after_create.len() - 1)
            .any(|call| matches!(call, MockCall::Submit(_))),
        "fresh approval submits nothing"
    );
    assert!(handle.current_input().is_neutral());

    // Replaying the pre-disconnect seq 5 after re-approval is rejected stale.
    host.handle_state(
        &state(5, 50_000, pressed),
        fresh_now + Duration::from_millis(5),
    );
    assert_eq!(host.snapshot().counters.updates_stale, 1);
    assert!(handle.current_input().is_neutral());

    // Fresh viewer states continue from seq 6; an older seq is still stale.
    host.handle_state(
        &state(6, 60_000, GamepadInput::neutral()),
        fresh_now + Duration::from_millis(10),
    );
    host.handle_state(
        &state(7, 70_000, pressed),
        fresh_now + Duration::from_millis(20),
    );
    assert_eq!(host.snapshot().state, GamepadSessionState::Active);
    host.handle_state(
        &state(5, 50_000, pressed),
        fresh_now + Duration::from_millis(30),
    );
    assert_eq!(host.snapshot().counters.updates_stale, 2);

    // A new SSC session resets sequence state on both sides.
    host.teardown_session();
    assert!(host.drain_outbox().is_empty());
    host.start_session(true);
    host.handle_request(&viewer_request(), fresh_now + Duration::from_secs(1));
    host.approve(fresh_now + Duration::from_secs(1))
        .expect("approve in new session");
    host.handle_state(
        &state(0, 1_000, GamepadInput::neutral()),
        fresh_now + Duration::from_secs(1) + Duration::from_millis(10),
    );
    assert_eq!(host.snapshot().state, GamepadSessionState::Active);
}

#[test]
fn deny_decision_reaches_viewer_over_wire_without_creating_device() {
    let (backend, handle) = MockBackend::new();
    let mut host = HostGamepad::new(Box::new(backend));
    host.start_session(true);
    host.set_enabled(true);
    host.drain_outbox();
    let now = Instant::now();
    host.handle_request(&viewer_request(), now);
    host.reject().expect("reject pending");
    assert!(!handle.is_created());
    let mut saw_deny = false;
    for message in host.drain_outbox() {
        if let Message::GamepadApproval(approval) = wire(message) {
            if approval.decision == GamepadDecision::Deny {
                saw_deny = true;
            }
        }
    }
    assert!(saw_deny, "deny approval round-tripped over the wire");
}

#[test]
fn mock_faulted_backend_fails_approval_honestly_without_devices() {
    let (backend, handle) = MockBackend::with_faults(MockFaults {
        create_error: Some("simulated create failure".into()),
        ..MockFaults::default()
    });
    let mut host = HostGamepad::new(Box::new(backend));
    host.start_session(true);
    host.set_enabled(true);
    host.drain_outbox();
    let now = Instant::now();
    host.handle_request(&viewer_request(), now);
    assert!(host.approve(now + Duration::from_millis(1)).is_err());
    assert!(!handle.is_created());
    assert_eq!(host.snapshot().state, GamepadSessionState::Error);
    assert!(host.snapshot().counters.backend_errors >= 1);
    let outbox = host.drain_outbox();
    assert!(outbox.iter().any(|m| matches!(
        m,
        Message::GamepadApproval(a) if a.decision == GamepadDecision::Deny
    )));
}
