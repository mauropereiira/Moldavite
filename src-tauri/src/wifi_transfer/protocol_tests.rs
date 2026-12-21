use super::*;
use proptest::prelude::*;
use std::io::Cursor;
use std::net::{TcpListener, TcpStream};

const SESSION: [u8; SESSION_LEN] = [7; SESSION_LEN];

fn connected() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    for stream in [&client, &server] {
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
    }
    (client, server)
}

fn handshake(
    sender_code: &'static str,
    receiver_code: &'static str,
    receiver_session: [u8; SESSION_LEN],
) -> (
    Result<Channel, ProtoError>,
    Result<Channel, HandshakeError>,
    TcpStream,
    TcpStream,
) {
    let (mut client, server) = connected();
    let mut server_side = server.try_clone().unwrap();
    let receiver = std::thread::spawn(move || {
        receiver_handshake(&mut server_side, receiver_code, &receiver_session, 2)
    });
    let sent = sender_handshake(&mut client, sender_code, &SESSION);
    (sent, receiver.join().unwrap(), client, server)
}

fn pair() -> (Channel, Channel) {
    let (sender, receiver, _, _) = handshake("123456", "123456", SESSION);
    (sender.unwrap(), receiver.unwrap())
}

fn sealed(channel: &mut Channel, kind: Kind, data: &[u8]) -> Vec<u8> {
    let mut wire = Vec::new();
    channel.send(&mut wire, kind, data).unwrap();
    wire
}

#[test]
fn matching_codes_agree_on_keys_both_ways() {
    let (sent, received, mut client, mut server) = handshake("123456", "123456", SESSION);
    let (mut sender, mut receiver) = (sent.unwrap(), received.unwrap());
    sender.send(&mut client, Kind::Offer, b"{}").unwrap();
    let (kind, data) = receiver.recv(&mut server, CHUNK).unwrap();
    assert_eq!((kind, data.as_slice()), (Kind::Offer, &b"{}"[..]));
    receiver.send(&mut server, Kind::Accept, &[]).unwrap();
    assert_eq!(sender.recv(&mut client, CHUNK).unwrap().0, Kind::Accept);
}

#[test]
fn wrong_code_is_refused_and_counted_on_the_receiver() {
    let (sent, received, _, _) = handshake("123457", "123456", SESSION);
    assert_eq!(sent.err(), Some(ProtoError::WrongCode { remaining: 2 }));
    let failure = received.err().unwrap();
    assert_eq!(failure.error, ProtoError::WrongCode { remaining: 2 });
    assert!(failure.counted);
}

#[test]
fn stale_session_is_refused_before_any_guess() {
    let (sent, received, _, _) = handshake("123456", "123456", [8; SESSION_LEN]);
    assert_eq!(sent.err(), Some(ProtoError::Refused(Refusal::Stale)));
    assert!(!received.err().unwrap().counted);
}

#[test]
fn receiver_closing_mid_handshake_is_reported_to_the_sender() {
    let (mut client, server) = connected();
    let closer = std::thread::spawn(move || {
        let mut server = server;
        let _ = read_frame(&mut server);
    });
    let result = sender_handshake(&mut client, "123456", &SESSION);
    closer.join().unwrap();
    assert!(matches!(
        result,
        Err(ProtoError::Closed | ProtoError::Io(_))
    ));
}

#[test]
fn sender_closing_after_hello_counts_as_a_guess() {
    let (client, mut server) = connected();
    let sender = std::thread::spawn(move || {
        let mut client = client;
        let (_, msg) = Spake2::<Ed25519Group>::start_a(
            &Password::new(b"000000"),
            &Identity::new(SENDER),
            &Identity::new(RECEIVER),
        );
        write_frame(
            &mut client,
            &Frame::Hello {
                version: VERSION,
                session: SESSION,
                pake: msg,
            },
        )
        .unwrap();
        let _ = read_frame(&mut client);
    });
    let failure = receiver_handshake(&mut server, "123456", &SESSION, 2)
        .err()
        .unwrap();
    sender.join().unwrap();
    assert!(failure.counted);
}

#[test]
fn replayed_frame_is_rejected() {
    let (mut sender, mut receiver) = pair();
    let wire = sealed(&mut sender, Kind::Chunk, b"first");
    receiver.recv(&mut Cursor::new(&wire), CHUNK).unwrap();
    assert_eq!(
        receiver.recv(&mut Cursor::new(&wire), CHUNK).err(),
        Some(ProtoError::Tampered)
    );
}

#[test]
fn reordered_frames_are_rejected() {
    let (mut sender, mut receiver) = pair();
    let _first = sealed(&mut sender, Kind::Chunk, b"first");
    let second = sealed(&mut sender, Kind::Chunk, b"second");
    assert_eq!(
        receiver.recv(&mut Cursor::new(&second), CHUNK).err(),
        Some(ProtoError::Tampered)
    );
}

#[test]
fn frame_from_another_session_is_rejected() {
    let (mut sender, _) = pair();
    let (_, mut other) = pair();
    let wire = sealed(&mut sender, Kind::Chunk, b"data");
    assert_eq!(
        other.recv(&mut Cursor::new(&wire), CHUNK).err(),
        Some(ProtoError::Tampered)
    );
}

#[test]
fn reflected_frame_is_rejected() {
    let (mut sender, _) = pair();
    let wire = sealed(&mut sender, Kind::Accept, &[]);
    assert_eq!(
        sender.recv(&mut Cursor::new(&wire), CHUNK).err(),
        Some(ProtoError::Tampered)
    );
}

#[test]
fn tampered_ciphertext_is_rejected() {
    let (mut sender, mut receiver) = pair();
    let mut wire = sealed(&mut sender, Kind::Chunk, b"data");
    let last = wire.len() - 1;
    wire[last] ^= 1;
    assert_eq!(
        receiver.recv(&mut Cursor::new(&wire), CHUNK).err(),
        Some(ProtoError::Tampered)
    );
}

#[test]
fn plaintext_frame_after_handshake_is_refused() {
    let (_, mut receiver) = pair();
    for (frame, error) in [
        (Frame::Confirm([0; 32]), ProtoError::Unexpected),
        (Frame::Refused(Refusal::Busy, 0), ProtoError::Malformed),
    ] {
        let mut wire = Vec::new();
        write_frame(&mut wire, &frame).unwrap();
        assert_eq!(
            receiver.recv(&mut Cursor::new(&wire), CHUNK).err(),
            Some(error)
        );
    }
}

#[test]
fn oversized_length_is_refused_before_reading_the_body() {
    let header = ((MAX_FRAME + 1) as u32).to_be_bytes();
    assert_eq!(
        read_frame(&mut Cursor::new(header)).err(),
        Some(ProtoError::Oversized)
    );
    assert_eq!(
        read_frame(&mut Cursor::new(u32::MAX.to_be_bytes())).err(),
        Some(ProtoError::Oversized)
    );
}

#[test]
fn truncated_and_empty_streams_are_distinguished() {
    assert_eq!(
        read_frame(&mut Cursor::new(Vec::<u8>::new())).err(),
        Some(ProtoError::Closed)
    );
    assert_eq!(
        read_frame(&mut Cursor::new(vec![0, 0])).err(),
        Some(ProtoError::Truncated)
    );
    let mut wire = Vec::new();
    write_frame(&mut wire, &Frame::Confirm([1; 32])).unwrap();
    wire.pop();
    assert_eq!(
        read_frame(&mut Cursor::new(wire)).err(),
        Some(ProtoError::Truncated)
    );
}

#[test]
fn oversized_chunk_cannot_be_sent() {
    let (mut sender, _) = pair();
    assert_eq!(
        sender.send(&mut Vec::new(), Kind::Chunk, &vec![0; CHUNK + 1]),
        Err(ProtoError::Oversized)
    );
}

#[test]
fn a_frame_too_long_for_its_phase_is_refused_from_its_header() {
    let (mut sender, mut receiver) = pair();
    let wire = sealed(&mut sender, Kind::Chunk, &[0; 100]);
    assert_eq!(
        receiver.recv(&mut Cursor::new(&wire[..4]), 10).err(),
        Some(ProtoError::Malformed)
    );
    assert!(receiver.recv(&mut Cursor::new(&wire), CHUNK).is_ok());
}

#[test]
fn codes_are_six_digits() {
    for _ in 0..100 {
        assert!(valid_code(&new_code()));
    }
    for bad in ["", "12345", "1234567", "12345a", "١٢٣٤٥٦", "123 45"] {
        assert!(!valid_code(bad), "{bad}");
    }
}

struct Fixed(u8);

impl rand_core::RngCore for Fixed {
    fn next_u32(&mut self) -> u32 {
        let mut bytes = [0; 4];
        self.fill_bytes(&mut bytes);
        u32::from_be_bytes(bytes)
    }
    fn next_u64(&mut self) -> u64 {
        u64::from(self.next_u32()) << 32 | u64::from(self.next_u32())
    }
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for byte in dest {
            *byte = self.0;
            self.0 = self.0.wrapping_mul(31).wrapping_add(7);
        }
    }
    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

impl rand_core::CryptoRng for Fixed {}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Known answers for version 1 of the wire format. A SPAKE2 or curve upgrade
/// that changes any of these bytes would stop older devices from pairing.
#[test]
fn wire_format_matches_version_1() {
    let password = Password::new(b"123456");
    let (a, hello) = Spake2::<Ed25519Group>::start_a_with_rng(
        &password,
        &Identity::new(SENDER),
        &Identity::new(RECEIVER),
        Fixed(1),
    );
    let (b, reply) = Spake2::<Ed25519Group>::start_b_with_rng(
        &password,
        &Identity::new(SENDER),
        &Identity::new(RECEIVER),
        Fixed(2),
    );
    let shared_a = a.finish(&reply).unwrap();
    assert_eq!(shared_a, b.finish(&hello).unwrap());
    let keys = derive(&shared_a, &SESSION, &hello, &reply);
    let mut channel = Channel::new(&keys.sender, &keys.receiver);
    let actual = [
        hex(&hello),
        hex(&reply),
        hex(&confirm_tag(&keys.sender_confirm, &keys.transcript)),
        hex(&confirm_tag(&keys.receiver_confirm, &keys.transcript)),
        hex(&sealed(&mut channel, Kind::Offer, b"{}")),
    ];
    assert_eq!(
        actual,
        [
            "4141db0db78f5b1c495d05d85f2c6b6d8dd4010be567c46082c880adc97c6e912e",
            "42cd4e6a7890330b1d176b1b45af56e4e38576bb36a35620e6cf09daac3bf62aaf",
            "4835f9c95483f10f828ffb51b5353a219afd5c717952f599a42ca4959f67b4f4",
            "5467a9538389a84d44269e108b42a2e74ef5c84f73f5d32e610f7f16ef16a291",
            "000000140564015953d62f0e93c0d289fe1bb5d6e17f8390",
        ]
    );
}

fn any_frame() -> impl Strategy<Value = Frame> {
    prop_oneof![
        (
            any::<[u8; SESSION_LEN]>(),
            prop::collection::vec(any::<u8>(), PAKE_LEN..=PAKE_LEN)
        )
            .prop_map(|(session, pake)| Frame::Hello {
                version: VERSION,
                session,
                pake
            }),
        prop::collection::vec(any::<u8>(), PAKE_LEN..=PAKE_LEN).prop_map(Frame::Reply),
        any::<[u8; 32]>().prop_map(Frame::Confirm),
        (1u8..=5, any::<u8>()).prop_map(|(r, n)| Frame::Refused(Refusal::from_byte(r).unwrap(), n)),
        prop::collection::vec(any::<u8>(), MIN_SEALED..=2048).prop_map(Frame::Sealed),
    ]
}

proptest! {
    #[test]
    fn parser_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..4096)) {
        let _ = parse(&bytes);
        let _ = read_frame(&mut Cursor::new(&bytes));
    }

    #[test]
    fn length_prefixed_garbage_never_panics(len in any::<u32>(), body in prop::collection::vec(any::<u8>(), 0..512)) {
        let mut wire = len.to_be_bytes().to_vec();
        wire.extend(body);
        let _ = read_frame(&mut Cursor::new(wire));
    }

    #[test]
    fn valid_frames_round_trip(frame in any_frame()) {
        let mut wire = Vec::new();
        write_frame(&mut wire, &frame).unwrap();
        prop_assert_eq!(read_frame(&mut Cursor::new(wire)).unwrap(), frame);
    }

    #[test]
    fn sealed_garbage_is_rejected(body in prop::collection::vec(any::<u8>(), 0..2048)) {
        let (_, mut receiver) = pair();
        let mut wire = Vec::new();
        wire.extend(((body.len() + 1) as u32).to_be_bytes());
        wire.push(SEALED);
        wire.extend(&body);
        prop_assert!(receiver.recv(&mut Cursor::new(wire), CHUNK).is_err());
    }
}
