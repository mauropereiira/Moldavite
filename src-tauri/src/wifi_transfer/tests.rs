use super::*;
use std::fs;

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "moldavite-wifi-test-{tag}-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn forge(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    for dir in ["daily", "weekly", "notes", "templates", "images"] {
        fs::create_dir_all(path.join(dir)).unwrap();
    }
    path
}

fn device() -> WifiTransfer {
    WifiTransfer::new(Box::new(|_| {}))
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Answers the offer the receiver shows, as its sheet would.
fn answer(device: &WifiTransfer, accept: bool) -> Result<(), String> {
    let id = device
        .status()
        .receive
        .and_then(|v| v.offer_id)
        .unwrap_or_default();
    device.decide(&id, accept)
}

fn receive_phase(device: &WifiTransfer) -> Phase {
    device.status().receive.unwrap().phase
}

fn send_view(device: &WifiTransfer) -> SendView {
    device.status().send.unwrap()
}

fn settled(phase: Phase) -> bool {
    matches!(phase, Phase::Done | Phase::Failed | Phase::Cancelled)
}

fn work_dirs(cache: &Path) -> Vec<String> {
    fs::read_dir(cache)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(WORK_PREFIX))
                .collect()
        })
        .unwrap_or_default()
}

struct Pair {
    tmp: Temp,
    source: PathBuf,
    receiver: WifiTransfer,
    sender: WifiTransfer,
    peer: discovery::Peer,
    code: String,
}

impl Pair {
    fn new() -> Self {
        let tmp = Temp::new("pair");
        let source = forge(&tmp.0, "Source");
        fs::create_dir(source.join("notes/Work")).unwrap();
        fs::write(source.join("notes/Work/plan.md"), "# Plan\n").unwrap();
        fs::write(source.join("notes/idea.md"), "idea").unwrap();
        fs::write(source.join("daily/2026-12-21.md"), "today").unwrap();
        fs::write(source.join("images/pic.png"), [137, 80, 78, 71]).unwrap();
        let receiver = device();
        receiver
            .start_receiving("Mac", tmp.0.join("cache-in"), false)
            .unwrap();
        let peer = receiver.receiver_peer();
        let code = receiver.status().receive.unwrap().code.unwrap();
        Self {
            source,
            receiver,
            sender: device(),
            peer,
            code,
            tmp,
        }
    }

    fn job(&self, selection: Option<Vec<String>>) -> SendJob {
        SendJob {
            notes: self.source.clone(),
            cache: self.tmp.0.join("cache-out"),
            selection,
            device: "iPhone".into(),
            pin: crate::folder_forges::Pin::none(),
        }
    }

    fn send(&self, code: &str) {
        self.sender
            .send_to(self.peer.clone(), code, self.job(None))
            .unwrap();
    }

    fn in_cache(&self) -> Vec<String> {
        work_dirs(&self.tmp.0.join("cache-in"))
    }
}

#[test]
fn forge_travels_into_the_import_preview_and_a_new_forge() {
    let pair = Pair::new();
    pair.send(&pair.code);
    wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
    let offer = pair.receiver.status().receive.unwrap().offer.unwrap();
    assert_eq!(offer.name, "Source");
    assert!(offer.sender.starts_with("iPhone "));
    assert!(!offer.selection);
    assert_eq!(
        (
            offer.counts.standalone_notes,
            offer.counts.daily_notes,
            offer.counts.images
        ),
        (2, 1, 1)
    );
    assert!(
        pair.in_cache().is_empty(),
        "nothing is written before Accept"
    );
    assert_eq!(send_view(&pair.sender).phase, Phase::Waiting);

    answer(&pair.receiver, true).unwrap();
    wait("sent", || settled(send_view(&pair.sender).phase));
    assert_eq!(
        send_view(&pair.sender).phase,
        Phase::Done,
        "{:?}",
        send_view(&pair.sender)
    );
    wait("received", || settled(receive_phase(&pair.receiver)));
    assert_eq!(receive_phase(&pair.receiver), Phase::Done);
    assert_eq!(pair.receiver.status().received, Some(offer.clone()));
    assert!(work_dirs(&pair.tmp.0.join("cache-out")).is_empty());

    let path = pair.receiver.received_path().unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), offer.size);
    let current = forge(&pair.tmp.0, "Current");
    let Outcome::Preview(preview) = export_import::transfer_received(
        &current,
        &pair.tmp.0,
        &path,
        Transfer::Preview,
        &crate::folder_forges::Pin::none(),
    )
    .unwrap() else {
        panic!("expected a preview");
    };
    let shown = serde_json::to_value(&preview).unwrap();
    assert_eq!(shown["newName"], "Source 2");
    assert_eq!(shown["counts"]["standaloneNotes"], 2);
    assert_eq!(shown["canReplace"], true);
    export_import::transfer_received(
        &current,
        &pair.tmp.0,
        &path,
        Transfer::New { expected: preview },
        &crate::folder_forges::Pin::none(),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(pair.tmp.0.join("Source 2/notes/Work/plan.md")).unwrap(),
        "# Plan\n"
    );
    assert!(pair.tmp.0.join("Source 2/images/pic.png").is_file());

    pair.receiver.discard_received();
    assert!(pair.in_cache().is_empty());
    assert_eq!(pair.receiver.status().received, None);
}

#[test]
fn selection_sends_only_the_chosen_notes() {
    let pair = Pair::new();
    pair.sender
        .send_to(
            pair.peer.clone(),
            &pair.code,
            pair.job(Some(vec!["notes/idea.md".into()])),
        )
        .unwrap();
    wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
    let offer = pair.receiver.status().receive.unwrap().offer.unwrap();
    assert!(offer.selection);
    assert_eq!(offer.name, "Selected notes");
    assert_eq!((offer.counts.standalone_notes, offer.counts.images), (1, 0));
    answer(&pair.receiver, true).unwrap();
    wait("received", || settled(receive_phase(&pair.receiver)));
    assert_eq!(receive_phase(&pair.receiver), Phase::Done);
}

#[test]
fn locked_note_in_a_selection_is_refused_before_connecting() {
    let pair = Pair::new();
    fs::write(pair.source.join("notes/secret.md.locked"), "v3$x").unwrap();
    pair.sender
        .send_to(
            pair.peer.clone(),
            &pair.code,
            pair.job(Some(vec!["notes/secret.md".into()])),
        )
        .unwrap();
    wait("failed", || settled(send_view(&pair.sender).phase));
    let view = send_view(&pair.sender);
    assert_eq!(view.phase, Phase::Failed);
    assert!(view.error.unwrap().message.contains("Unlock"));
    assert_eq!(receive_phase(&pair.receiver), Phase::Listening);
}

#[cfg(unix)]
#[test]
fn export_failures_reach_the_screen_without_local_paths() {
    let pair = Pair::new();
    let outside = pair.tmp.0.join("outside.md");
    fs::write(&outside, "elsewhere").unwrap();
    std::os::unix::fs::symlink(&outside, pair.source.join("notes/linked.md")).unwrap();
    pair.send(&pair.code);
    wait("failed", || settled(send_view(&pair.sender).phase));
    let view = send_view(&pair.sender);
    assert_eq!(view.phase, Phase::Failed);
    let message = view.error.unwrap().message;
    assert!(
        !message.contains("/var/") && !message.contains("/Users/"),
        "{message}"
    );
    assert!(message.contains("notes/linked.md"), "{message}");
    assert_eq!(receive_phase(&pair.receiver), Phase::Listening);
}

#[test]
fn absolute_paths_are_cut_from_failure_messages() {
    for (raw, shown) in [
        (
            "Failed to create ZIP file: Failed to write /tmp/x/transfer.zip: Unsupported file or link 'notes/a.md'",
            "Failed to create ZIP file: Unsupported file or link 'notes/a.md'",
        ),
        ("Unsafe Forge directory: /Users/someone/Forge/notes", "Unsafe Forge directory"),
        ("Refusing linked path: '/a b/c'", "Refusing linked path"),
        (r"Cannot read C:\Users\someone\Forge", "Couldn’t prepare the notes to send."),
        ("/only/a/path", "Couldn’t prepare the notes to send."),
        ("Unlock 'notes/secret.md' first", "Unlock 'notes/secret.md' first"),
        (r"Cannot read \\server\share\Forge\notes", "Couldn’t prepare the notes to send."),
        (r"Cannot read \\?\C:\Users\someone\Forge", "Couldn’t prepare the notes to send."),
        (r"Cannot read \\?\UNC\server\share\Forge", "Couldn’t prepare the notes to send."),
        ("Cannot read //server/share/Forge", "Couldn’t prepare the notes to send."),
        ("Cannot read file:///Users/someone/Forge", "Couldn’t prepare the notes to send."),
        ("Cannot read Forge/notes", "Couldn’t prepare the notes to send."),
        ("Cannot add 'notes/../../etc': denied", "denied"),
        ("Permission denied (os error 13)", "Permission denied (os error 13)"),
    ] {
        assert_eq!(path_free(raw), shown, "{raw}");
    }
}

#[test]
fn wrong_codes_are_counted_and_end_the_session_after_three() {
    let pair = Pair::new();
    let wrong = if pair.code == "000000" {
        "111111"
    } else {
        "000000"
    };
    for (left, kind) in [
        (2, FailureKind::WrongCode),
        (1, FailureKind::WrongCode),
        (0, FailureKind::TooManyAttempts),
    ] {
        pair.send(wrong);
        wait("refused", || settled(send_view(&pair.sender).phase));
        let view = send_view(&pair.sender);
        assert_eq!(view.error.as_ref().map(|e| e.kind), Some(kind), "{view:?}");
        wait("counted", || {
            pair.receiver.status().receive.unwrap().attempts_left == left
        });
    }
    wait("receiver stopped", || {
        settled(receive_phase(&pair.receiver))
    });
    let view = pair.receiver.status().receive.unwrap();
    assert_eq!(view.error.unwrap().kind, FailureKind::TooManyAttempts);
    assert!(TcpStream::connect_timeout(&pair.peer.addrs[0].0, CONNECT_TIMEOUT).is_err());
    pair.send(&pair.code);
    wait("closed", || settled(send_view(&pair.sender).phase));
    assert_eq!(send_view(&pair.sender).phase, Phase::Failed);
}

#[test]
fn declining_tells_the_sender_and_writes_nothing() {
    let pair = Pair::new();
    pair.send(&pair.code);
    wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
    answer(&pair.receiver, false).unwrap();
    wait("declined", || settled(send_view(&pair.sender).phase));
    assert_eq!(
        send_view(&pair.sender).error.unwrap().kind,
        FailureKind::Declined
    );
    wait("receiver", || settled(receive_phase(&pair.receiver)));
    assert_eq!(receive_phase(&pair.receiver), Phase::Cancelled);
    assert!(pair.in_cache().is_empty());
    assert_eq!(pair.receiver.received_path(), None);
}

#[test]
fn sender_cancelling_while_waiting_is_seen_by_the_receiver() {
    let pair = Pair::new();
    pair.send(&pair.code);
    wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
    pair.sender.cancel_send();
    wait("sender", || settled(send_view(&pair.sender).phase));
    assert_eq!(send_view(&pair.sender).phase, Phase::Cancelled);
    wait("receiver", || settled(receive_phase(&pair.receiver)));
    let view = pair.receiver.status().receive.unwrap();
    assert_eq!(view.error.unwrap().kind, FailureKind::Gone);
    assert!(pair.in_cache().is_empty());
}

#[test]
fn closing_the_receive_sheet_stops_listening() {
    let pair = Pair::new();
    pair.receiver.stop_receiving();
    wait("stopped", || settled(receive_phase(&pair.receiver)));
    assert_eq!(receive_phase(&pair.receiver), Phase::Cancelled);
    wait("port closed", || {
        TcpStream::connect_timeout(&pair.peer.addrs[0].0, Duration::from_millis(200)).is_err()
    });
    let again = pair
        .receiver
        .start_receiving("Mac", pair.tmp.0.join("cache-in"), false)
        .unwrap();
    assert!(again.receive.unwrap().code.is_some_and(|c| !c.is_empty()));
}

#[test]
fn one_session_at_a_time() {
    let pair = Pair::new();
    assert!(pair
        .receiver
        .start_receiving("Mac", pair.tmp.0.join("cache-in"), false)
        .is_err());
    assert!(pair.receiver.start_browsing().is_err());
}

fn raw_sender(pair: &Pair) -> (TcpStream, Channel) {
    let stream = TcpStream::connect(pair.peer.addrs[0].0).unwrap();
    prepare_stream(&stream, Duration::from_secs(10)).unwrap();
    let session = session_bytes(&pair.peer.id).unwrap();
    let channel = protocol::sender_handshake(&mut &stream, &pair.code, &session).unwrap();
    (stream, channel)
}

fn offer_json(size: u64) -> Vec<u8> {
    serde_json::to_vec(&Offer {
        sender: "Mac TEST".into(),
        name: "Raw".into(),
        selection: false,
        counts: ImportResult::default(),
        size,
    })
    .unwrap()
}

fn receiver_failure(pair: &Pair) -> FailureKind {
    wait("receiver", || settled(receive_phase(&pair.receiver)));
    pair.receiver.status().receive.unwrap().error.unwrap().kind
}

#[test]
fn oversized_offer_is_declined_before_accept() {
    let pair = Pair::new();
    let (stream, mut channel) = raw_sender(&pair);
    channel
        .send(
            &mut &stream,
            Kind::Offer,
            &offer_json(MAX_ARCHIVE_FILE_BYTES + 1),
        )
        .unwrap();
    assert_eq!(channel.recv(&mut &stream, CHUNK).unwrap().0, Kind::Decline);
    assert_eq!(receiver_failure(&pair), FailureKind::TooLarge);
    assert!(pair.in_cache().is_empty());
}

#[test]
fn offer_with_unknown_fields_is_refused() {
    let pair = Pair::new();
    let (stream, mut channel) = raw_sender(&pair);
    channel
        .send(&mut &stream, Kind::Offer, br#"{"sender":"a","name":"b","selection":false,"counts":{"weeklyNotes":0,"skipped":0,"bytes":0,"dailyNotes":0,"standaloneNotes":0,"templates":0,"images":0},"size":5,"path":"/etc"}"#)
        .unwrap();
    assert_eq!(receiver_failure(&pair), FailureKind::Invalid);
}

fn accepted(pair: &Pair, size: u64) -> (TcpStream, Channel) {
    let (stream, mut channel) = raw_sender(pair);
    channel
        .send(&mut &stream, Kind::Offer, &offer_json(size))
        .unwrap();
    wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
    answer(&pair.receiver, true).unwrap();
    assert_eq!(channel.recv(&mut &stream, CHUNK).unwrap().0, Kind::Accept);
    (stream, channel)
}

#[test]
fn more_bytes_than_offered_are_refused_and_removed() {
    let pair = Pair::new();
    let (stream, mut channel) = accepted(&pair, 10);
    channel.send(&mut &stream, Kind::Chunk, &[0; 11]).unwrap();
    assert_eq!(receiver_failure(&pair), FailureKind::Invalid);
    assert!(pair.in_cache().is_empty());
}

#[test]
fn fewer_bytes_than_offered_are_refused_and_removed() {
    let pair = Pair::new();
    let (stream, mut channel) = accepted(&pair, 10);
    channel.send(&mut &stream, Kind::Chunk, &[0; 5]).unwrap();
    channel.send(&mut &stream, Kind::End, &[]).unwrap();
    assert_eq!(receiver_failure(&pair), FailureKind::Gone);
    assert!(pair.in_cache().is_empty());
}

#[test]
fn sender_vanishing_mid_stream_leaves_nothing() {
    let pair = Pair::new();
    let (stream, mut channel) = accepted(&pair, 10);
    channel.send(&mut &stream, Kind::Chunk, &[0; 5]).unwrap();
    drop(stream);
    assert_eq!(receiver_failure(&pair), FailureKind::Gone);
    assert!(pair.in_cache().is_empty());
    assert_eq!(pair.receiver.received_path(), None);
}

#[test]
fn tampered_stream_is_refused_and_removed() {
    let pair = Pair::new();
    let (stream, _) = accepted(&pair, 10);
    protocol::write_frame(&mut &stream, &protocol::Frame::Sealed(vec![0; 40])).unwrap();
    assert_eq!(receiver_failure(&pair), FailureKind::Invalid);
    assert!(pair.in_cache().is_empty());
}

#[test]
fn only_local_addresses_are_admitted() {
    for local in [
        "192.168.1.4",
        "10.0.0.2",
        "172.16.5.1",
        "169.254.3.3",
        "127.0.0.1",
        "fe80::1",
        "fd00::1",
        "::1",
        "::ffff:192.168.0.2",
    ] {
        assert!(is_local(local.parse().unwrap()), "{local}");
    }
    for remote in [
        "8.8.8.8",
        "100.64.0.1",
        "172.32.0.1",
        "2001:db8::1",
        "::ffff:8.8.8.8",
    ] {
        assert!(!is_local(remote.parse().unwrap()), "{remote}");
    }
}

#[test]
fn labels_cannot_spoof_or_overflow() {
    assert_eq!(clean_label("Mac\u{202e}KCAP"), "MacKCAP");
    assert_eq!(clean_label("\n\t"), "Unknown device");
    assert_eq!(clean_label(&"x".repeat(100)).chars().count(), 40);
    assert!(device_label("Mac", &[0, 1, 2, 3]).starts_with("Mac "));
    assert!(device_label("Mauro’s laptop", &[0; 4]).starts_with("Device "));
}

#[test]
fn session_ids_and_codes_are_validated() {
    let id = session_hex(&[0xab; SESSION_LEN]);
    assert!(valid_session_hex(&id));
    assert_eq!(session_bytes(&id), Some([0xab; SESSION_LEN]));
    assert!(!valid_session_hex(&id.to_uppercase()));
    assert!(session_bytes("zz").is_none());
    let pair = Pair::new();
    assert!(pair
        .sender
        .send_to(pair.peer.clone(), "12345", pair.job(None))
        .is_err());
}

#[test]
fn leftovers_are_swept_at_launch() {
    let tmp = Temp::new("sweep");
    fs::create_dir(tmp.0.join("moldavite-wifi-in-1")).unwrap();
    fs::create_dir(tmp.0.join("keep")).unwrap();
    sweep(&tmp.0);
    assert_eq!(work_dirs(&tmp.0), Vec::<String>::new());
    assert!(tmp.0.join("keep").is_dir());
}

#[test]
fn a_late_advertising_error_stops_listening_and_start_again_does_not_hang() {
    let tmp = Temp::new("advert");
    let device = Arc::new(device());
    let hook: Arc<Mutex<Option<discovery::OnError>>> = Arc::default();
    let slot = hook.clone();
    device
        .start_receiving_with("Mac", tmp.0.join("cache"), move |_, _, _, on_error| {
            *slot.lock().unwrap() = Some(on_error);
            Ok(None)
        })
        .unwrap();
    let port = device.receiver_peer().port;
    let on_error = hook.lock().unwrap().take().unwrap();
    on_error(discovery::PERMISSION_DENIED.into());
    wait("failed", || receive_phase(&device) == Phase::Failed);
    let error = device.status().receive.unwrap().error.unwrap();
    assert_eq!(error.kind, FailureKind::Permission);
    wait("listener closed", || {
        TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(200),
        )
        .is_err()
    });
    let (done, started) = mpsc::channel();
    let again = device.clone();
    let cache = tmp.0.join("cache");
    std::thread::spawn(move || {
        let _ = done.send(
            again
                .start_receiving_with("Mac", cache, |_, _, _, _| Ok(None))
                .is_ok(),
        );
    });
    assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(true));
    device.stop_receiving();
}

#[test]
fn a_start_while_another_start_is_ending_the_last_session_is_refused() {
    let tmp = Temp::new("overlap");
    let device = Arc::new(device());
    let (release, hold) = mpsc::channel::<()>();
    let cancel = Arc::new(Cancel::default());
    cancel.cancel();
    device.control.lock().unwrap().receive = Some(Session {
        cancel,
        decisions: None,
        thread: Some(std::thread::spawn(move || {
            let _ = hold.recv();
        })),
        peer: None,
    });
    let first = device.clone();
    let cache = tmp.0.join("cache");
    let starting = std::thread::spawn(move || {
        first
            .start_receiving_with("Mac", cache, |_, _, _, _| Ok(None))
            .map(|status| status.receive.unwrap().session)
    });
    wait("first start joining", || {
        device.control.lock().unwrap().receive.is_none()
    });
    assert!(device
        .start_receiving_with("Mac", tmp.0.join("cache"), |_, _, _, _| Ok(None))
        .is_err());
    release.send(()).unwrap();
    let session = starting.join().unwrap().unwrap();
    assert_eq!(device.status().receive.unwrap().session, session);
    device.stop_receiving();
}

#[test]
fn sending_needs_the_live_browse_session() {
    let pair = Pair::new();
    *pair.sender.shared.peers.lock().unwrap() = vec![pair.peer.clone()];
    assert!(pair
        .sender
        .send(&pair.peer.id, &pair.code, pair.job(None))
        .is_err());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(receive_phase(&pair.receiver), Phase::Listening);
    assert!(pair.in_cache().is_empty());
}

#[test]
fn leaving_the_foreground_forgets_the_devices_found() {
    let pair = Pair::new();
    *pair.sender.shared.peers.lock().unwrap() = vec![pair.peer.clone()];
    pair.sender.stop_all();
    assert!(pair.sender.shared.peers.lock().unwrap().is_empty());
}

#[test]
fn the_app_backgrounding_or_closing_stops_everything() {
    assert!(stops_transfers(&tauri::WindowEvent::Destroyed));
    assert!(!stops_transfers(&tauri::WindowEvent::Focused(false)));
}

fn counts(notes: u32, bytes: u64) -> ImportResult {
    ImportResult {
        standalone_notes: notes,
        bytes,
        ..ImportResult::default()
    }
}

fn zip_with(entries: &[(&str, &[u8])], kind: Option<&str>) -> Vec<u8> {
    use std::io::Write as _;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    if let Some(kind) = kind {
        let bytes: usize = entries.iter().map(|(_, d)| d.len()).sum();
        let marker = serde_json::json!({
            "version": 1, "kind": kind, "appVersion": "2.13.0", "created": "2026-12-21T00:00:00Z",
            "counts": counts(entries.len() as u32, bytes as u64), "entries": entries.len()
        });
        zip.set_comment(format!("moldavite-archive.json\n{marker}"))
            .unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Streams `archive` under an offer the receiver accepts; returns how the
/// receiver ended.
fn deliver(pair: &Pair, archive: &[u8], selection: bool, offered: ImportResult) -> Phase {
    let (stream, mut channel) = raw_sender(pair);
    let offer = Offer {
        sender: "Mac TEST".into(),
        name: "Raw".into(),
        selection,
        counts: offered,
        size: archive.len() as u64,
    };
    channel
        .send(
            &mut &stream,
            Kind::Offer,
            &serde_json::to_vec(&offer).unwrap(),
        )
        .unwrap();
    wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
    answer(&pair.receiver, true).unwrap();
    assert_eq!(channel.recv(&mut &stream, CHUNK).unwrap().0, Kind::Accept);
    for chunk in archive.chunks(CHUNK) {
        channel.send(&mut &stream, Kind::Chunk, chunk).unwrap();
    }
    channel.send(&mut &stream, Kind::End, &[]).unwrap();
    wait("receiver", || settled(receive_phase(&pair.receiver)));
    receive_phase(&pair.receiver)
}

fn refused_as_not_offered(pair: &Pair, phase: Phase) {
    assert_eq!(phase, Phase::Failed);
    assert_eq!(
        pair.receiver.status().receive.unwrap().error.unwrap().kind,
        FailureKind::Invalid
    );
    assert_eq!(pair.receiver.received_path(), None);
    assert!(pair.in_cache().is_empty());
}

fn forge_archive(pair: &Pair) -> (Vec<u8>, ImportResult) {
    let path = pair.tmp.0.join("forge.zip");
    let counts = export_import::write_transfer_archive(
        &pair.source,
        &path,
        None,
        &crate::folder_forges::Pin::none(),
    )
    .unwrap();
    (fs::read(&path).unwrap(), counts)
}

#[test]
fn a_whole_forge_offered_as_a_selection_is_refused() {
    let pair = Pair::new();
    let (archive, real) = forge_archive(&pair);
    let phase = deliver(&pair, &archive, true, real);
    refused_as_not_offered(&pair, phase);
}

#[test]
fn counts_that_differ_from_the_offer_are_refused() {
    let pair = Pair::new();
    let (archive, _) = forge_archive(&pair);
    let phase = deliver(&pair, &archive, false, ImportResult::default());
    refused_as_not_offered(&pair, phase);
}

#[test]
fn an_archive_without_a_current_marker_is_refused() {
    let pair = Pair::new();
    let archive = zip_with(&[("notes/a.md", b"a")], None);
    let phase = deliver(&pair, &archive, false, counts(1, 1));
    refused_as_not_offered(&pair, phase);
}

#[test]
fn a_selection_holds_only_markdown_notes() {
    let pair = Pair::new();
    let archive = zip_with(&[("notes/a.txt", b"a")], Some("selection"));
    let phase = deliver(&pair, &archive, true, counts(1, 1));
    refused_as_not_offered(&pair, phase);

    let pair = Pair::new();
    let archive = zip_with(&[("notes/a.md", b"a")], Some("selection"));
    assert_eq!(deliver(&pair, &archive, true, counts(1, 1)), Phase::Done);
}

#[test]
fn a_forge_preview_names_files_that_are_not_notes() {
    let pair = Pair::new();
    fs::write(pair.source.join("notes/readme.txt"), "plain").unwrap();
    fs::write(pair.source.join("images/readme.txt"), "plain").unwrap();
    fs::write(pair.source.join("images/fake.png"), "plain").unwrap();
    let (archive, real) = forge_archive(&pair);
    assert_eq!(deliver(&pair, &archive, false, real), Phase::Done);
    let current = forge(&pair.tmp.0, "Current");
    let path = pair.receiver.received_path().unwrap();
    let Outcome::Preview(preview) = export_import::transfer_received(
        &current,
        &pair.tmp.0,
        &path,
        Transfer::Preview,
        &crate::folder_forges::Pin::none(),
    )
    .unwrap() else {
        panic!("expected a preview");
    };
    let preview = serde_json::to_value(&preview).unwrap();
    assert_eq!(preview["otherFiles"], 3);
    assert_eq!(preview["counts"]["images"], 1);
}

/// Seconds until the receiver closes `stream`, reading whatever it sends.
fn closed_after(stream: &TcpStream) -> f64 {
    let start = Instant::now();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let mut buf = [0; 64];
    while let Ok(n) = (&*stream).read(&mut buf) {
        if n == 0 {
            break;
        }
    }
    start.elapsed().as_secs_f64()
}

#[test]
fn a_dribbled_handshake_is_cut_off_at_one_deadline() {
    let pair = Pair::new();
    let stream = TcpStream::connect(pair.peer.addrs[0].0).unwrap();
    let mut writer = stream.try_clone().unwrap();
    std::thread::spawn(move || {
        let mut hello = 51u32.to_be_bytes().to_vec();
        hello.extend([1, 1]);
        for byte in hello {
            if writer.write_all(&[byte]).is_err() {
                break;
            }
            std::thread::sleep(HANDSHAKE_TIMEOUT / 3);
        }
    });
    let elapsed = closed_after(&stream);
    assert!(elapsed < HANDSHAKE_TIMEOUT.as_secs_f64() + 1.0, "{elapsed}");
    let view = pair.receiver.status().receive.unwrap();
    assert_eq!((view.phase, view.attempts_left), (Phase::Listening, 3));
    pair.send(&pair.code);
    wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
}

#[test]
fn a_hello_of_the_wrong_length_is_refused_before_its_body() {
    let pair = Pair::new();
    let mut stream = TcpStream::connect(pair.peer.addrs[0].0).unwrap();
    stream
        .write_all(&(protocol::MAX_FRAME as u32).to_be_bytes())
        .unwrap();
    assert!(closed_after(&stream) < 0.5);
    assert_eq!(receive_phase(&pair.receiver), Phase::Listening);
}

#[test]
fn a_partial_frame_while_deciding_does_not_hold_the_receiver() {
    for header in [[0, 0], [0, 1]] {
        let pair = Pair::new();
        let (mut stream, mut channel) = raw_sender(&pair);
        channel
            .send(&mut &stream, Kind::Offer, &offer_json(10))
            .unwrap();
        wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
        stream.write_all(&header).unwrap();
        if header == [0, 1] {
            stream.write_all(&[0, 0]).unwrap();
        }
        let start = Instant::now();
        wait("failed", || settled(receive_phase(&pair.receiver)));
        assert!(
            start.elapsed() < HANDSHAKE_TIMEOUT / 2,
            "{:?}",
            start.elapsed()
        );
        assert_eq!(receive_phase(&pair.receiver), Phase::Failed);
        assert!(pair.in_cache().is_empty());
    }
}

#[test]
fn the_code_is_gone_once_a_sender_pairs_and_a_failed_session_lets_its_socket_go() {
    let pair = Pair::new();
    let listening = pair.receiver.status().receive.unwrap();
    assert_eq!(listening.code.as_deref(), Some(pair.code.as_str()));
    assert_eq!(listening.session.len(), 32);
    assert_ne!(listening.session, pair.peer.id);
    let (stream, mut channel) = raw_sender(&pair);
    wait("paired", || {
        pair.receiver.status().receive.unwrap().code.is_none()
    });
    channel
        .send(&mut &stream, Kind::Offer, &offer_json(0))
        .unwrap();
    assert_eq!(receiver_failure(&pair), FailureKind::Invalid);
    assert!(closed_after(&stream) < 2.0);
    let ended = pair.receiver.status().receive.unwrap();
    assert_eq!(ended.session, listening.session);
    assert_eq!(
        (ended.code, ended.offer, ended.offer_id),
        (None, None, None)
    );
}

#[test]
fn an_ended_session_keeps_no_offer() {
    let declined = Pair::new();
    declined.send(&declined.code);
    wait("offer", || {
        receive_phase(&declined.receiver) == Phase::Offer
    });
    assert!(declined.receiver.status().receive.unwrap().offer.is_some());
    answer(&declined.receiver, false).unwrap();
    wait("declined", || settled(receive_phase(&declined.receiver)));
    let view = declined.receiver.status().receive.unwrap();
    assert_eq!((view.code, view.offer, view.offer_id), (None, None, None));

    let accepted = Pair::new();
    accepted.send(&accepted.code);
    wait("offer", || {
        receive_phase(&accepted.receiver) == Phase::Offer
    });
    answer(&accepted.receiver, true).unwrap();
    wait("received", || settled(receive_phase(&accepted.receiver)));
    let status = accepted.receiver.status();
    assert_eq!(status.receive.as_ref().unwrap().phase, Phase::Done);
    assert!(status.received.is_some());
    assert_eq!(status.receive.unwrap().offer, None);
}

#[test]
fn the_cipher_key_schedule_is_wiped_on_drop() {
    fn wiped<T: zeroize::ZeroizeOnDrop>() {}
    wiped::<aes_gcm::aes::Aes256>();
}

#[test]
fn every_status_change_gets_a_newer_revision() {
    let pair = Pair::new();
    let listening = pair.receiver.status().revision;
    assert!(listening > 0);
    pair.receiver.stop_all();
    assert!(pair.receiver.status().revision > listening);
}

fn test_lan() -> lan::Lan {
    lan::Lan::of(&[
        ("lo0", 1, "127.0.0.1", "255.0.0.0", false),
        ("en0", 4, "192.168.10.5", "255.255.255.0", false),
        ("en0", 4, "fe80::1c", "ffff:ffff:ffff:ffff::", false),
        ("en1", 6, "10.0.0.5", "255.255.255.0", false),
        ("utun4", 9, "10.240.0.1", "255.255.255.0", true),
        ("utun5", 10, "fd7a:115c:a1e0::5", "ffff:ffff:ffff::", false),
        ("awdl0", 11, "fe80::99", "ffff:ffff:ffff:ffff::", false),
    ])
}

#[test]
fn only_the_on_link_network_counts_as_local() {
    let lan = test_lan();
    for (ip, interface, admitted) in [
        ("192.168.10.77", 4, true),
        ("fe80::2", 4, true),
        ("127.0.0.1", 1, true),
        ("10.0.0.88", 6, true),
        ("10.0.0.88", 4, false),
        ("127.0.0.1", 4, false),
        ("192.168.10.77", 1, false),
        ("192.168.2.77", 4, false),
        ("10.240.0.2", 9, false),
        ("172.23.1.1", 4, false),
        ("fd7a:115c:a1e0::1", 10, false),
        ("100.64.1.2", 4, false),
        ("8.8.8.8", 4, false),
        ("0.0.0.0", 4, false),
    ] {
        assert_eq!(
            lan.on_interface(ip.parse().unwrap(), interface),
            admitted,
            "{ip} on {interface}"
        );
    }
}

#[test]
fn a_connection_counts_only_when_both_ends_share_an_interface() {
    let lan = test_lan();
    for (local, remote, link) in [
        ("192.168.10.5", "192.168.10.7", Some(4)),
        ("10.0.0.5", "10.0.0.88", Some(6)),
        ("127.0.0.1", "127.0.0.1", Some(1)),
        ("192.168.10.5", "10.0.0.88", None),
        ("10.0.0.5", "192.168.10.7", None),
        ("192.168.10.5", "127.0.0.1", None),
        ("127.0.0.1", "192.168.10.7", None),
        ("10.240.0.1", "10.240.0.2", None),
    ] {
        assert_eq!(
            lan.link(local.parse().unwrap(), remote.parse().unwrap()),
            link,
            "{local} to {remote}"
        );
    }
}

#[test]
fn discovery_keeps_only_addresses_on_the_interface_they_were_found_on() {
    let lan = test_lan();
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    let routes = discovery::routes(
        [
            (ip("192.168.10.7"), 4),
            (ip("10.0.0.88"), 4),
            (ip("127.0.0.1"), 4),
            (ip("10.0.0.88"), 6),
            (ip("192.168.10.7"), 4),
        ],
        80,
        &lan,
    );
    assert_eq!(
        routes,
        vec![
            (SocketAddr::from(([192, 168, 10, 7], 80)), 4),
            (SocketAddr::from(([10, 0, 0, 88], 80)), 6),
        ]
    );
}

#[test]
fn a_send_connects_only_through_the_interface_an_address_was_found_on() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let lan = lan::Lan::current();
    let tried = std::cell::RefCell::new(Vec::new());
    let mut attempt = |addr: &SocketAddr, wait| {
        tried.borrow_mut().push(*addr);
        TcpStream::connect_timeout(addr, wait)
    };
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let found_elsewhere = unreachable_peer(vec![(addr, u32::MAX)]);
    assert!(connect_with(
        &found_elsewhere,
        &Cancel::default(),
        &lan,
        deadline,
        &mut attempt
    )
    .is_err());
    assert!(tried.borrow().is_empty());
    let on_loopback = unreachable_peer(vec![(addr, lan.loopback_index())]);
    assert!(connect_with(
        &on_loopback,
        &Cancel::default(),
        &lan,
        deadline,
        &mut attempt
    )
    .is_ok());
}

#[test]
fn connecting_never_looks_a_host_name_up() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let peer = discovery::Peer {
        id: "0".repeat(32),
        label: "Mac TEST".into(),
        host: "localhost.".into(),
        port: listener.local_addr().unwrap().port(),
        addrs: Vec::new(),
    };
    assert!(connect(&peer, &Cancel::default()).is_err());
}

fn unreachable_peer(addrs: Vec<(SocketAddr, u32)>) -> discovery::Peer {
    discovery::Peer {
        id: "0".repeat(32),
        label: "Mac TEST".into(),
        host: "h.local.".into(),
        port: 9,
        addrs,
    }
}

#[test]
fn connecting_shares_one_deadline_across_addresses() {
    let peer = unreachable_peer(
        (1..=8)
            .map(|i| {
                (
                    SocketAddr::from(([127, 0, 0, i], 9)),
                    lan::Lan::current().loopback_index(),
                )
            })
            .collect(),
    );
    let waits = Mutex::new(Vec::new());
    let start = Instant::now();
    let budget = Duration::from_millis(300);
    let result = connect_with(
        &peer,
        &Cancel::default(),
        &lan::Lan::current(),
        start + budget,
        |_, wait| {
            waits.lock().unwrap().push(wait);
            std::thread::sleep(wait.min(Duration::from_millis(100)));
            Err(ErrorKind::TimedOut.into())
        },
    );
    assert_eq!(result.unwrap_err().kind, FailureKind::Gone);
    assert!(start.elapsed() < budget * 2, "{:?}", start.elapsed());
    let waits = waits.lock().unwrap();
    assert!(waits.iter().all(|w| *w <= budget), "{waits:?}");
}

#[test]
fn a_cancelled_send_stops_connecting() {
    let peer = unreachable_peer(
        (1..=8)
            .map(|i| {
                (
                    SocketAddr::from(([127, 0, 0, i], 9)),
                    lan::Lan::current().loopback_index(),
                )
            })
            .collect(),
    );
    let cancel = Cancel::default();
    let mut attempts = 0;
    let result = connect_with(
        &peer,
        &cancel,
        &lan::Lan::current(),
        Instant::now() + CONNECT_TIMEOUT,
        |_, _| {
            attempts += 1;
            cancel.cancel();
            Err(ErrorKind::TimedOut.into())
        },
    );
    assert_eq!(result.unwrap_err().kind, FailureKind::Cancelled);
    assert_eq!(attempts, 1);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let peer = unreachable_peer(vec![(
        listener.local_addr().unwrap(),
        lan::Lan::current().loopback_index(),
    )]);
    let cancel = Cancel::default();
    let result = connect_with(
        &peer,
        &cancel,
        &lan::Lan::current(),
        Instant::now() + CONNECT_TIMEOUT,
        |addr, wait| {
            let stream = TcpStream::connect_timeout(addr, wait);
            cancel.cancel();
            stream
        },
    );
    assert_eq!(result.unwrap_err().kind, FailureKind::Cancelled);
}

#[test]
fn a_decision_before_any_offer_is_refused() {
    let pair = Pair::new();
    assert!(pair.receiver.decide("", true).is_err());
    pair.send(&pair.code);
    wait("offer", || receive_phase(&pair.receiver) == Phase::Offer);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(receive_phase(&pair.receiver), Phase::Offer);
    assert_eq!(send_view(&pair.sender).phase, Phase::Waiting);
    assert!(pair.in_cache().is_empty());

    assert!(pair.receiver.decide("0", true).is_err());
    assert!(answer(&pair.receiver, true).is_ok());
    assert!(answer(&pair.receiver, false).is_err());
    wait("received", || settled(receive_phase(&pair.receiver)));
    assert_eq!(receive_phase(&pair.receiver), Phase::Done);
}

#[cfg(not(windows))]
fn mock_app() -> tauri::App<tauri::test::MockRuntime> {
    use tauri::Manager;
    let app = tauri::test::mock_builder()
        .invoke_handler(tauri::generate_handler![wifi_watch, wifi_stop_all])
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let watchers = Watchers::default();
    app.manage(WifiTransfer::new(watchers.notifier()));
    app.manage(watchers);
    app
}

#[cfg(not(windows))]
fn window(
    app: &tauri::App<tauri::test::MockRuntime>,
    label: &str,
) -> tauri::WebviewWindow<tauri::test::MockRuntime> {
    tauri::WebviewWindowBuilder::new(app, label, Default::default())
        .build()
        .unwrap()
}

#[cfg(not(windows))]
fn call(
    webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    command: &str,
) -> Result<tauri::ipc::InvokeResponseBody, serde_json::Value> {
    tauri::test::get_ipc_response(
        webview,
        tauri::webview::InvokeRequest {
            cmd: command.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: webview.url().unwrap(),
            body: serde_json::json!({ "updates": "__CHANNEL__:7" }).into(),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.into(),
        },
    )
}

#[cfg(not(windows))]
#[test]
fn only_the_main_window_reaches_wifi_transfer() {
    let app = mock_app();
    let main = window(&app, "main");
    let other = window(&app, "other");
    let answer = call(&main, "wifi_watch");
    assert!(answer.is_ok(), "{answer:?}");
    for command in ["wifi_watch", "wifi_stop_all"] {
        let refused = format!("{:?}", call(&other, command));
        assert!(
            refused.contains("only available in the main window"),
            "{refused}"
        );
    }
}

#[test]
fn status_reaches_the_latest_watchers_only() {
    let watchers = Watchers::default();
    let heard: Arc<Mutex<Vec<usize>>> = Arc::default();
    for i in 0..MAX_WATCHERS + 2 {
        let heard = heard.clone();
        watchers.add(tauri::ipc::Channel::new(move |_| {
            heard.lock().unwrap().push(i);
            Ok(())
        }));
    }
    let device = WifiTransfer::new(watchers.notifier());
    device.stop_all();
    let mut heard = heard.lock().unwrap().clone();
    heard.sort();
    heard.dedup();
    assert_eq!(heard, (2..MAX_WATCHERS + 2).collect::<Vec<_>>());
}

#[test]
fn a_page_watching_again_keeps_one_channel() {
    let watchers = Watchers::default();
    let heard = Arc::new(Mutex::new(0));
    let sink = heard.clone();
    let channel = tauri::ipc::Channel::new(move |_| {
        *sink.lock().unwrap() += 1;
        Ok(())
    });
    for _ in 0..MAX_WATCHERS + 2 {
        watchers.add(channel.clone());
    }
    WifiTransfer::new(watchers.notifier()).stop_all();
    assert_eq!(*heard.lock().unwrap(), 1);
}

#[cfg(not(windows))]
#[test]
fn status_is_never_broadcast_as_an_event() {
    use tauri::{Listener, Manager};
    let app = mock_app();
    let heard: Arc<Mutex<Vec<&str>>> = Arc::default();
    for label in ["main", "other"] {
        let heard = heard.clone();
        window(&app, label).listen("wifi-transfer", move |_| heard.lock().unwrap().push(label));
    }
    let anyone = heard.clone();
    app.listen_any("wifi-transfer", move |_| anyone.lock().unwrap().push("any"));
    app.state::<WifiTransfer>().stop_all();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        heard.lock().unwrap().is_empty(),
        "{:?}",
        heard.lock().unwrap()
    );
}

fn run_dir() -> PathBuf {
    PathBuf::from(std::env::var("WIFI_RUN_DIR").expect("WIFI_RUN_DIR"))
}

fn report(what: &str, status: &Status) {
    println!("{what}: {}", serde_json::to_string(status).unwrap());
}

/// Manual cross-process run against a real network and real discovery.
/// `WIFI_RUN_DIR=<dir> cargo test --lib manual_receive -- --ignored --nocapture`
/// on one device, `manual_send` (with `WIFI_SOURCE=<forge>`) on the other.
#[test]
#[ignore]
fn manual_receive() {
    let dir = run_dir();
    let device = device();
    let status = device
        .start_receiving(
            &std::env::var("WIFI_DEVICE").unwrap_or("Mac".into()),
            dir.join("cache"),
            true,
        )
        .unwrap();
    let view = status.receive.clone().unwrap();
    fs::write(
        dir.join("receiver"),
        format!(
            "{}\n{}\n",
            view.label,
            view.code.clone().unwrap_or_default()
        ),
    )
    .unwrap();
    report("listening", &status);
    let start = Instant::now();
    let mut last = Phase::Listening;
    loop {
        let status = device.status();
        let phase = status.receive.as_ref().unwrap().phase;
        if phase != last {
            report("phase", &status);
            last = phase;
        }
        if phase == Phase::Offer && status.receive.as_ref().unwrap().offer_id.is_some() {
            let _ = answer(&device, std::env::var("WIFI_DECLINE").is_err());
        }
        if settled(phase) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(600), "timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
    let Some(path) = device.received_path() else {
        return;
    };
    let current = forge(&dir, "Current");
    let Outcome::Preview(preview) = export_import::transfer_received(
        &current,
        &dir,
        &path,
        Transfer::Preview,
        &crate::folder_forges::Pin::none(),
    )
    .unwrap() else {
        panic!("expected a preview");
    };
    println!("preview: {}", serde_json::to_string(&preview).unwrap());
    let done = export_import::transfer_received(
        &current,
        &dir,
        &path,
        Transfer::New { expected: preview },
        &crate::folder_forges::Pin::none(),
    )
    .unwrap();
    println!("imported: {}", serde_json::to_string(&done).unwrap());
    device.discard_received();
}

#[test]
#[ignore]
fn manual_send() {
    let dir = run_dir();
    let device = device();
    device.start_browsing().unwrap();
    let want = std::env::var("WIFI_PEER").ok();
    let start = Instant::now();
    let peer = loop {
        let label = want.clone().or_else(|| {
            fs::read_to_string(dir.join("receiver"))
                .ok()?
                .lines()
                .next()
                .map(String::from)
        });
        let peers = device.status().peers;
        if let Some(peer) = peers
            .iter()
            .find(|p| label.as_deref().is_some_and(|l| p.label.starts_with(l)))
        {
            break peer.clone();
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "no receiver among {peers:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    report("found", &device.status());
    let code = std::env::var("WIFI_CODE").unwrap_or_else(|_| {
        fs::read_to_string(dir.join("receiver"))
            .unwrap()
            .lines()
            .nth(1)
            .unwrap()
            .to_string()
    });
    let job = || SendJob {
        notes: PathBuf::from(std::env::var("WIFI_SOURCE").expect("WIFI_SOURCE")),
        cache: dir.join("cache-out"),
        selection: std::env::var("WIFI_PATHS")
            .ok()
            .map(|p| p.split(',').map(String::from).collect()),
        device: "Mac".into(),
        pin: crate::folder_forges::Pin::none(),
    };
    let attempt = |code: &str| {
        device.send(&peer.id, code, job()).unwrap();
        let mut last = Phase::Preparing;
        loop {
            let status = device.status();
            let phase = status.send.as_ref().unwrap().phase;
            if phase != last {
                report("phase", &status);
                last = phase;
            }
            if settled(phase) {
                return status.send.unwrap();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    if std::env::var("WIFI_WRONG_FIRST").is_ok() {
        let wrong = if code == "000000" { "111111" } else { "000000" };
        let view = attempt(wrong);
        assert_eq!(view.error.unwrap().kind, FailureKind::WrongCode);
    }
    let view = attempt(&code);
    println!("final: {view:?}");
}
