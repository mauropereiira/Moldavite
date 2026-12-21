//! Wi-Fi transfer wire protocol.
//!
//! A frame is a 4-byte big-endian length, a type byte and a body. The length is
//! checked against [`MAX_FRAME`] before anything is allocated. The sender proves
//! the receiver's one-time code with SPAKE2, so a guess needs a live session and
//! nothing seen on the network can be tested offline. Both sides then confirm
//! the key, and every later message is sealed with AES-256-GCM under its own
//! direction's key and a counter nonce, so a replayed, reordered, reflected or
//! altered frame fails to open.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub(crate) const VERSION: u8 = 1;
pub(crate) const SESSION_LEN: usize = 16;
pub(crate) const CHUNK: usize = 64 * 1024;
const PAKE_LEN: usize = 33;
const TAG_LEN: usize = 16;
const MIN_SEALED: usize = 1 + TAG_LEN;
pub(crate) const MAX_FRAME: usize = 1 + 1 + CHUNK + TAG_LEN;
const HELLO_FRAME: usize = 1 + 1 + SESSION_LEN + PAKE_LEN;
const REPLY_FRAME: usize = 1 + PAKE_LEN;
const CONFIRM_FRAME: usize = 1 + 32;
const REFUSED_FRAME: usize = 1 + 2;

const HELLO: u8 = 1;
const REPLY: u8 = 2;
const CONFIRM: u8 = 3;
const REFUSED: u8 = 4;
const SEALED: u8 = 5;

const SENDER: &[u8] = b"moldavite-wifi/1 sender";
const RECEIVER: &[u8] = b"moldavite-wifi/1 receiver";
const SEALED_AAD: &[u8] = b"moldavite-wifi/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    WrongCode = 1,
    Stale = 2,
    Version = 3,
    Busy = 4,
    Closed = 5,
}

impl Refusal {
    fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            1 => Self::WrongCode,
            2 => Self::Stale,
            3 => Self::Version,
            4 => Self::Busy,
            5 => Self::Closed,
            _ => return None,
        })
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Frame {
    Hello {
        version: u8,
        session: [u8; SESSION_LEN],
        pake: Vec<u8>,
    },
    Reply(Vec<u8>),
    Confirm([u8; 32]),
    Refused(Refusal, u8),
    Sealed(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Offer = 1,
    Accept = 2,
    Decline = 3,
    Chunk = 4,
    End = 5,
    Received = 6,
    Cancel = 7,
}

impl Kind {
    fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            1 => Self::Offer,
            2 => Self::Accept,
            3 => Self::Decline,
            4 => Self::Chunk,
            5 => Self::End,
            6 => Self::Received,
            7 => Self::Cancel,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProtoError {
    Io(ErrorKind),
    Closed,
    Truncated,
    Oversized,
    Malformed,
    WrongCode { remaining: u8 },
    Refused(Refusal),
    Tampered,
    Unexpected,
}

#[derive(Debug)]
pub(crate) struct HandshakeError {
    pub(crate) error: ProtoError,
    /// The peer got far enough to test one guess at the code.
    pub(crate) counted: bool,
}

pub(crate) fn new_code() -> Zeroizing<String> {
    use rand::RngExt;
    let code = rand::rand_core::UnwrapErr(rand::rngs::SysRng).random_range(0..1_000_000);
    Zeroizing::new(format!("{code:06}"))
}

pub(crate) fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}

fn fill(r: &mut impl Read, buf: &mut [u8], at_boundary: bool) -> Result<(), ProtoError> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..]) {
            Ok(0) if filled == 0 && at_boundary => return Err(ProtoError::Closed),
            Ok(0) => return Err(ProtoError::Truncated),
            Ok(n) => filled += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(ProtoError::Io(e.kind())),
        }
    }
    Ok(())
}

/// A stream whose reads and writes all share one absolute deadline, so a
/// peer sending a byte at a time cannot stretch a phase past its limit.
pub(crate) struct Timed<'a> {
    stream: &'a TcpStream,
    until: Instant,
}

impl<'a> Timed<'a> {
    pub(crate) fn until(stream: &'a TcpStream, until: Instant) -> Self {
        Self { stream, until }
    }

    pub(crate) fn within(stream: &'a TcpStream, limit: Duration) -> Self {
        Self::until(stream, Instant::now() + limit)
    }

    fn left(&self) -> std::io::Result<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(ErrorKind::TimedOut.into())
        } else {
            Ok(left)
        }
    }
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.stream.set_read_timeout(Some(self.left()?))?;
        (&*self.stream).read(buf)
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.stream.set_write_timeout(Some(self.left()?))?;
        (&*self.stream).write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        (&*self.stream).flush()
    }
}

#[cfg(test)]
pub(crate) fn read_frame(r: &mut impl Read) -> Result<Frame, ProtoError> {
    read_frame_where(r, |_| true)
}

/// Reads one frame whose length `allowed` accepts, checked before the body
/// is read, so a frame the current phase can't hold is refused at once.
fn read_frame_where(
    r: &mut impl Read,
    allowed: impl Fn(usize) -> bool,
) -> Result<Frame, ProtoError> {
    let mut header = [0; 4];
    fill(r, &mut header, true)?;
    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_FRAME {
        return Err(ProtoError::Oversized);
    }
    if len == 0 || !allowed(len) {
        return Err(ProtoError::Malformed);
    }
    let mut body = Zeroizing::new(vec![0; len]);
    fill(r, &mut body, false)?;
    parse(&body)
}

pub(crate) fn parse(body: &[u8]) -> Result<Frame, ProtoError> {
    let (&kind, rest) = body.split_first().ok_or(ProtoError::Malformed)?;
    match (kind, rest.len()) {
        (HELLO, n) if n == 1 + SESSION_LEN + PAKE_LEN => Ok(Frame::Hello {
            version: rest[0],
            session: rest[1..=SESSION_LEN].try_into().unwrap(),
            pake: rest[1 + SESSION_LEN..].to_vec(),
        }),
        (REPLY, PAKE_LEN) => Ok(Frame::Reply(rest.to_vec())),
        (CONFIRM, 32) => Ok(Frame::Confirm(rest.try_into().unwrap())),
        (REFUSED, 2) => Refusal::from_byte(rest[0])
            .map(|reason| Frame::Refused(reason, rest[1]))
            .ok_or(ProtoError::Malformed),
        (SEALED, n) if (MIN_SEALED..=MAX_FRAME - 1).contains(&n) => {
            Ok(Frame::Sealed(rest.to_vec()))
        }
        _ => Err(ProtoError::Malformed),
    }
}

pub(crate) fn write_frame(w: &mut impl Write, frame: &Frame) -> Result<(), ProtoError> {
    let mut body = Vec::with_capacity(64);
    match frame {
        Frame::Hello {
            version,
            session,
            pake,
        } => {
            body.extend([HELLO, *version]);
            body.extend(session);
            body.extend(pake);
        }
        Frame::Reply(pake) => {
            body.push(REPLY);
            body.extend(pake);
        }
        Frame::Confirm(tag) => {
            body.push(CONFIRM);
            body.extend(tag);
        }
        Frame::Refused(reason, remaining) => body.extend([REFUSED, *reason as u8, *remaining]),
        Frame::Sealed(sealed) => {
            body.push(SEALED);
            body.extend(sealed);
        }
    }
    if body.len() > MAX_FRAME {
        return Err(ProtoError::Oversized);
    }
    let io = |e: std::io::Error| ProtoError::Io(e.kind());
    w.write_all(&(body.len() as u32).to_be_bytes())
        .map_err(io)?;
    w.write_all(&body).map_err(io)?;
    w.flush().map_err(io)
}

struct Keys {
    sender: Zeroizing<[u8; 32]>,
    receiver: Zeroizing<[u8; 32]>,
    sender_confirm: Zeroizing<[u8; 32]>,
    receiver_confirm: Zeroizing<[u8; 32]>,
    transcript: [u8; 32],
}

fn derive(shared: &[u8], session: &[u8; SESSION_LEN], hello: &[u8], reply: &[u8]) -> Keys {
    let hkdf = hkdf::Hkdf::<Sha256>::new(Some(session), shared);
    let expand = |label: &[u8]| {
        let mut key = Zeroizing::new([0; 32]);
        hkdf.expand(label, key.as_mut()).unwrap();
        key
    };
    Keys {
        sender: expand(b"moldavite-wifi/1 sender key"),
        receiver: expand(b"moldavite-wifi/1 receiver key"),
        sender_confirm: expand(b"moldavite-wifi/1 sender confirm"),
        receiver_confirm: expand(b"moldavite-wifi/1 receiver confirm"),
        transcript: Sha256::new()
            .chain_update(session)
            .chain_update(hello)
            .chain_update(reply)
            .finalize()
            .into(),
    }
}

fn confirm_mac(key: &[u8; 32], transcript: &[u8; 32]) -> Hmac<Sha256> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
    mac.update(transcript);
    mac
}

fn confirm_tag(key: &[u8; 32], transcript: &[u8; 32]) -> [u8; 32] {
    confirm_mac(key, transcript).finalize().into_bytes().into()
}

fn confirm_ok(key: &[u8; 32], transcript: &[u8; 32], tag: &[u8; 32]) -> bool {
    confirm_mac(key, transcript).verify_slice(tag).is_ok()
}

pub(crate) struct Channel {
    seal: Aes256Gcm,
    open: Aes256Gcm,
    sent: u64,
    received: u64,
}

fn nonce(counter: u64) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[4..].copy_from_slice(&counter.to_be_bytes());
    nonce
}

impl Channel {
    fn new(seal: &[u8; 32], open: &[u8; 32]) -> Self {
        Self {
            seal: Aes256Gcm::new(seal.into()),
            open: Aes256Gcm::new(open.into()),
            sent: 0,
            received: 0,
        }
    }

    pub(crate) fn send(
        &mut self,
        w: &mut impl Write,
        kind: Kind,
        data: &[u8],
    ) -> Result<(), ProtoError> {
        if data.len() > CHUNK {
            return Err(ProtoError::Oversized);
        }
        let mut plain = Zeroizing::new(Vec::with_capacity(1 + data.len()));
        plain.push(kind as u8);
        plain.extend_from_slice(data);
        let sealed = self
            .seal
            .encrypt(
                &Nonce::from(nonce(self.sent)),
                Payload {
                    msg: &plain,
                    aad: SEALED_AAD,
                },
            )
            .map_err(|_| ProtoError::Malformed)?;
        self.sent = self.sent.checked_add(1).ok_or(ProtoError::Oversized)?;
        write_frame(w, &Frame::Sealed(sealed))
    }

    /// Receives one message carrying at most `max_data` bytes.
    pub(crate) fn recv(
        &mut self,
        r: &mut impl Read,
        max_data: usize,
    ) -> Result<(Kind, Zeroizing<Vec<u8>>), ProtoError> {
        let Frame::Sealed(sealed) = read_frame_where(r, |n| {
            (1 + MIN_SEALED..=1 + 1 + max_data + TAG_LEN).contains(&n)
        })?
        else {
            return Err(ProtoError::Unexpected);
        };
        let mut plain = Zeroizing::new(
            self.open
                .decrypt(
                    &Nonce::from(nonce(self.received)),
                    Payload {
                        msg: &sealed,
                        aad: SEALED_AAD,
                    },
                )
                .map_err(|_| ProtoError::Tampered)?,
        );
        self.received = self.received.checked_add(1).ok_or(ProtoError::Oversized)?;
        let kind = plain
            .first()
            .copied()
            .and_then(Kind::from_byte)
            .ok_or(ProtoError::Malformed)?;
        plain.remove(0);
        Ok((kind, plain))
    }
}

fn refusal(reason: Refusal, remaining: u8) -> ProtoError {
    match reason {
        Refusal::WrongCode => ProtoError::WrongCode { remaining },
        other => ProtoError::Refused(other),
    }
}

pub(crate) fn sender_handshake<S: Read + Write>(
    stream: &mut S,
    code: &str,
    session: &[u8; SESSION_LEN],
) -> Result<Channel, ProtoError> {
    let (state, hello) = Spake2::<Ed25519Group>::start_a(
        &Password::new(code.as_bytes()),
        &Identity::new(SENDER),
        &Identity::new(RECEIVER),
    );
    write_frame(
        stream,
        &Frame::Hello {
            version: VERSION,
            session: *session,
            pake: hello.clone(),
        },
    )?;
    let reply = match read_frame_where(stream, |n| n == REPLY_FRAME || n == REFUSED_FRAME)? {
        Frame::Reply(reply) => reply,
        Frame::Refused(reason, remaining) => return Err(refusal(reason, remaining)),
        _ => return Err(ProtoError::Unexpected),
    };
    let shared = Zeroizing::new(state.finish(&reply).map_err(|_| ProtoError::Malformed)?);
    let keys = derive(&shared, session, &hello, &reply);
    write_frame(
        stream,
        &Frame::Confirm(confirm_tag(&keys.sender_confirm, &keys.transcript)),
    )?;
    match read_frame_where(stream, |n| n == CONFIRM_FRAME || n == REFUSED_FRAME)? {
        Frame::Confirm(tag) if confirm_ok(&keys.receiver_confirm, &keys.transcript, &tag) => {
            Ok(Channel::new(&keys.sender, &keys.receiver))
        }
        Frame::Confirm(_) => Err(ProtoError::Tampered),
        Frame::Refused(reason, remaining) => Err(refusal(reason, remaining)),
        _ => Err(ProtoError::Unexpected),
    }
}

/// `remaining` is how many guesses the session has left if this one fails;
/// the sender is told so it can say how many tries are left.
pub(crate) fn receiver_handshake<S: Read + Write>(
    stream: &mut S,
    code: &str,
    session: &[u8; SESSION_LEN],
    remaining: u8,
) -> Result<Channel, HandshakeError> {
    let early = |error| HandshakeError {
        error,
        counted: false,
    };
    let counted = |error| HandshakeError {
        error,
        counted: true,
    };
    let (version, theirs, hello) =
        match read_frame_where(stream, |n| n == HELLO_FRAME).map_err(early)? {
            Frame::Hello {
                version,
                session,
                pake,
            } => (version, session, pake),
            _ => return Err(early(ProtoError::Unexpected)),
        };
    let refuse = |stream: &mut S, reason| {
        let _ = write_frame(stream, &Frame::Refused(reason, remaining));
        early(ProtoError::Refused(reason))
    };
    if version != VERSION {
        return Err(refuse(stream, Refusal::Version));
    }
    if theirs != *session {
        return Err(refuse(stream, Refusal::Stale));
    }
    let (state, reply) = Spake2::<Ed25519Group>::start_b(
        &Password::new(code.as_bytes()),
        &Identity::new(SENDER),
        &Identity::new(RECEIVER),
    );
    write_frame(stream, &Frame::Reply(reply.clone())).map_err(counted)?;
    let shared = Zeroizing::new(
        state
            .finish(&hello)
            .map_err(|_| counted(ProtoError::Malformed))?,
    );
    let keys = derive(&shared, session, &hello, &reply);
    match read_frame_where(stream, |n| n == CONFIRM_FRAME).map_err(counted)? {
        Frame::Confirm(tag) if confirm_ok(&keys.sender_confirm, &keys.transcript, &tag) => {}
        Frame::Confirm(_) => {
            let _ = write_frame(stream, &Frame::Refused(Refusal::WrongCode, remaining));
            return Err(counted(ProtoError::WrongCode { remaining }));
        }
        _ => return Err(counted(ProtoError::Unexpected)),
    }
    write_frame(
        stream,
        &Frame::Confirm(confirm_tag(&keys.receiver_confirm, &keys.transcript)),
    )
    .map_err(counted)?;
    Ok(Channel::new(&keys.receiver, &keys.sender))
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
