# Wi-Fi transfer: protocol and security

Settings → Data → **Send over Wi-Fi…** and **Receive over Wi-Fi…** (and
**Send over Wi-Fi…** in the note selection's export dialog) move a Forge, or
selected notes, from one device to another on the same local network. There is
no server, account or iCloud step. The payload is the archive Export Forge (or
the selection export) writes, and the receiver opens it in the same preview and
New / Merge / Replace flow as Import Forge. Only the transport is new.

Code: `src-tauri/src/wifi_transfer/` (`protocol.rs` wire format and keys,
`mod.rs` sessions and limits, `discovery*.rs` Bonjour/mDNS),
`src/components/settings/WifiTransfer.tsx`, `src/lib/transfer/wifiTransfer.ts`.

## Flow

1. The receiver opens Receive over Wi-Fi. Rust binds a TCP port, picks a random
   128-bit session id and a 6-digit one-time code, and advertises
   `_moldavite._tcp` with TXT `v=1`, `id=<session id>`, `label=<device label>`.
   The label is the device kind plus four characters from the session id
   ("Mac 7F3K"). The instance name is the session id, and so is the host the
   service points to (`<session id>.local.`). On macOS and iOS that host is
   published for this session only, with an A record for each of the
   device's own local network addresses, so the computer's Bonjour name
   (often a person's name) isn't tied to the advert. If there is no such
   address, or Bonjour turns the records down, the advert falls back to the
   device's default host name. No user or Forge name is published.
2. The sender opens Send over Wi-Fi, picks that label from the list and types
   the code.
3. The sender builds the archive, connects, and runs the handshake below.
4. The sender sends an offer (its own label, Forge name or "Selected notes",
   counts, archive size). The receiver shows it with **Accept** and
   **Decline**. Nothing is written before Accept.
5. After Accept the archive streams in 64 KiB chunks, followed by an end
   marker, into a private 0700 directory in the app cache.
6. Before confirming receipt, the receiver checks that the archive is what
   was accepted: it must carry a current Moldavite marker of the offered kind
   (Forge or selection), and the marker, the entries and the offer must agree
   on every count. A selection may only hold Markdown notes the selection
   export could have written (`notes/…`, or directly in `daily/` or `weekly/`),
   with no folders or other files. Anything else is deleted and the sender is
   told it was refused. Otherwise it confirms receipt and closes the session.
   Older unmarked ZIPs can still go through Import Forge, but not over Wi-Fi.
7. The receiver opens the normal import preview. For a whole Forge it counts
   as images only files in `images/` whose name and first bytes match a type
   the app saves (PNG, JPEG, GIF, WebP, SVG), and lists every other file that
   isn't a Markdown note, in `images/` or elsewhere. The "Markdown only" line
   for a selection appears only when that is true. Every check Import Forge runs
   (entry limits, path validation, central directory checks, marker counts,
   conflict counts, confirmation before Replace) applies unchanged.
   `wifi_import_received` takes no path from the webview. The backend uses
   the file it stored.

## Wire format

Every frame is `u32` big-endian length, a type byte and a body. The length is
checked against `MAX_FRAME` (64 KiB + 18 bytes) before anything is allocated,
and every frame type has an exact or bounded body length. Unknown types, wrong
lengths and an empty frame are refused. Each phase also caps the length it
will read, checked from the 4-byte header before any body is read: a Hello must
be exactly 51 bytes, a Reply or Confirm its exact size (or a 3-byte Refused),
the sealed offer at most 4 KiB of data, an answer, end marker or
acknowledgement no data at all, and only chunks the full 64 KiB.

| Frame   | Direction         | Body                                          |
| ------- | ----------------- | --------------------------------------------- |
| Hello   | sender → receiver | version, 16-byte session id, SPAKE2 message A |
| Reply   | receiver → sender | SPAKE2 message B                              |
| Confirm | both              | HMAC-SHA256 key confirmation (32 bytes)       |
| Refused | receiver → sender | reason, guesses left                          |
| Sealed  | both              | AES-256-GCM ciphertext of `kind ‖ data`       |

Sealed kinds: Offer (JSON, at most 4 KiB, unknown fields refused), Accept,
Decline, Chunk (1 byte to 64 KiB), End, Received, Cancel.

## Keys

- **SPAKE2 (Ed25519 group, RustCrypto `spake2`)** with the code as password and
  fixed sender/receiver identities. Using roles A and B rather than the
  symmetric mode rules out reflection.
- **HKDF-SHA256** over the SPAKE2 output, salted with the session id, gives four
  keys: sender→receiver, receiver→sender, and one confirmation key per side.
- **Key confirmation before any payload.** The sender sends HMAC(sender
  confirm key, SHA-256(session id ‖ A ‖ B)) first. The receiver checks it in
  constant time before sending its own confirmation, so a wrong guess gets no
  key-dependent value back. The sender then checks the receiver's
  confirmation, which a fake receiver cannot produce.
- **AES-256-GCM** per direction, nonce = 32 zero bits ‖ 64-bit message
  counter. Each side expects the exact next counter, so a replayed, reordered,
  dropped or reflected frame, or one from another session, fails to open. A
  truncated stream is detected by the End frame and the exact size from the
  offer.
- Keys, the code, the SPAKE2 output and plaintext buffers are held in
  `Zeroizing`. The AES key schedule and the GHASH state are wiped on drop on
  every backend, through the `zeroize` feature of `aes-gcm` that note locking
  already enables (it turns on `aes`, `ghash` and `polyval` `zeroize`; a test
  checks the AES half).
  The SPAKE2 crate does not zeroize its internal scalars or its copies of the
  code. They live only until `finish`. Memory wiping is best effort, not a
  guarantee against someone who can read the process's memory.
- The code is shown only while listening. It is cleared from the status as
  soon as a sender pairs, and the offer and its id are cleared when the
  session ends. The Receive sheet follows a separate random session id, not
  the code. When a session ends for any reason, its socket is closed, so the
  peer sees the connection end at once.

## Why these choices

- **A PAKE rather than a code-derived key.** A 6-digit code has only 20 bits.
  Used directly as a key, or as a Noise PSK, anyone who records one session
  could test all million codes offline. With SPAKE2, each live connection can
  test exactly one guess, and a recording reveals nothing. A 6-digit code is
  short enough to read across a room and type on a phone.
- **Three guesses per code.** A guess counts as soon as a sender has been sent
  a Reply. After three failures the receiver stops listening and a new code is
  needed. An attacker's chance per code is 3 in 1,000,000. Sessions are also
  serialized and time-limited, so guessing cannot be parallelized.
- **Explicit Accept.** Even a correct code (someone who saw the screen) only
  lets the sender offer. The receiver sees the sender label, counts and size,
  and declines anything unexpected. After Accept, the import preview is a
  second chance to cancel before any note is touched.
- **Existing crypto stack.** AES-GCM, SHA-2, HKDF and HMAC come from the
  RustCrypto crates the app already uses for note locking. New crates are
  `spake2`, `hkdf`, `hmac` and, on Windows and Linux only, `mdns-sd`.
  `spake2` is RustCrypto's implementation and is used by magic-wormhole.rs. It
  has not had an independent audit. It runs on `curve25519-dalek`, which has.
  Only stable releases are used: `spake2` 0.4.0 on curve25519-dalek 4.1.3.
  RustSec flags that dalek version (RUSTSEC-2026-0620) for a scalar
  multiplication bug in its AVX-512 IFMA backend, fixed in 5.1. dalek selects
  that backend only on a nightly compiler for `x86_64`, and Moldavite builds
  with stable Rust, which the advisory names as the workaround. So
  `src-tauri/.cargo/audit.toml` ignores exactly that advisory, with this
  reasoning, and `scripts/check-rust-toolchain.sh` runs after every Rust
  toolchain setup in CI and release. It fails on a non-stable `rustc`. It fails
  on any override of the compiler Cargo uses: `RUSTC`, `RUSTC_WRAPPER`,
  `RUSTC_WORKSPACE_WRAPPER`, their `CARGO_BUILD_RUSTC` style forms, or `rustc`,
  a wrapper or `rustflags` in any Cargo config file. It fails on a
  target-specific `CARGO_TARGET_<triple>_RUSTFLAGS`, on a
  `curve25519_dalek_backend` cfg in the Rust flags, on a `Cargo.lock` that
  doesn't satisfy `Cargo.toml` (`cargo metadata --locked`), and on any dalek
  version other than 4.1.3, so the exception is reviewed again when dalek
  moves. It can't see a `--config` argument or a `cargo +toolchain` in a later
  step, and the workflows use neither. A known-answer test
  (`wire_format_matches_version_1`) pins the SPAKE2 messages,
  confirmation tags and first sealed frame, so a future upgrade can't silently
  change the wire format.

## Network exposure and limits

- **Listening only while Receive is open.** The listener and advertisement
  start with the sheet and stop when it closes, when the app is hidden or goes
  to the background (`visibilitychange` calls `wifi_stop_all`), after one
  successful transfer, and after three wrong codes. The advertisement is
  withdrawn as soon as a sender proves the code. Rust also stops everything
  when the main window is destroyed and, on iOS, when the app resigns active
  (`WindowEvent::Suspended`), so a webview that never reports being hidden
  still can't leave a listener running.
- **Sending only from a live search.** `wifi_send` is refused unless the
  search the sheet started is still running, and leaving the foreground or
  closing the sheet forgets the devices it found. A send still waiting for
  notes to save is dropped if the sheet closes or the app is hidden meanwhile.
- **One session at a time.** A device cannot receive and send at once, and the
  receiver serves one connection at a time. A start that has to wait for the
  last session to end keeps the slot, so a second start meanwhile is refused,
  and the Receive sheet follows only the newest start it made.
- **Same network only.** A private address isn't enough, because VPNs and
  routed office networks use them too. A peer must be on the subnet of one of
  this device's own interfaces that reaches other devices directly: up, not
  point-to-point, and not a VPN tunnel (`utun`, `ipsec`, `ppp`, `tun`, `tap`,
  `wg`) or Apple's AWDL/LLW peer-to-peer links. The address must also be
  private (10/8, 172.16/12, 192.168/16), link-local (169.254/16, fe80::/10) or
  IPv6 ULA (fc00::/7). Carrier-grade NAT (100.64/10, used by Tailscale) never
  counts. An address counts only on the subnet of the interface it was found
  on, and discovery keeps that interface with it, so a receiver's answer can't
  steer the sender onto another network. Loopback counts only when it was
  found on the loopback interface. The receiver listens on all interfaces but
  closes, unread, any connection whose two ends aren't on one such interface
  (its own address there and the peer on that subnet). The sender connects
  only to the addresses discovery returned, and keeps a connection only if its
  local end is on the interface the address was found on. Discovery uses the `local.`
  domain explicitly, so it is multicast DNS only. Bonjour results count only
  from such interfaces that have an IPv4 subnet (receivers listen on IPv4
  only), the service host must be a `.local.` name, and its
  addresses are looked up with `DNSServiceGetAddrInfo` on the interface the
  service was found on. The sender never looks a host name up through
  ordinary DNS. It connects only to the addresses discovery returned.
- **Timeouts.** Each is an absolute deadline shared by every read and write in
  its phase, so a peer that sends one byte at a time can't stretch it.
  Connect 5 s in total across every address of the device, and a cancelled
  send stops trying at once, even with a connection just made; the whole
  handshake and the offer 15 s from the connection;
  120 s for the receiver to accept; each 64 KiB chunk 30 s; 60 s for the final
  acknowledgement. While the receiver decides, the sender may only send a
  Cancel, and a frame then has 2 s to arrive in full, so a half-sent frame
  can't hold the decision. A connection that fails the handshake is closed at
  once without spending a guess unless it reached the Reply.
- **Size.** An offer above the archive import cap is declined before Accept
  (2 GiB of entries plus directory overhead, `MAX_ARCHIVE_FILE_BYTES`). While
  streaming, the receiver stops as soon as the bytes exceed the offered size,
  and refuses a short stream. Chunks go straight to disk and are never
  buffered whole. A failed or cancelled transfer deletes its directory, and
  launch sweeps any `moldavite-wifi-*` directories a crash left behind.
- **Bounded discovery.** Advertisements are unauthenticated, so the browser
  ignores instance names that aren't a session id, tracks at most 64
  instances, queues at most 128 lookups, resolves at most 8 at a time, lists
  at most 32 devices, and publishes the list once per batch of replies rather
  than once per device. A withdrawn instance leaves the queue at once, and a
  lookup starts only for an interface the instance is still seen on. A
  resolution that fails or hasn't answered in 5 s is retried on the next
  interface the instance was seen on, in turn, so each gets its turn. Reply
  flags are read only from replies that report success.
- **No local paths on screen.** Status skips the redaction IPC errors get, so
  an export failure is logged in full and shown only in parts that hold no
  `/`, `\`, `~` or `:` beyond a quoted Forge-relative path such as
  `'notes/a.md'`. If nothing is left, a fixed message is shown instead, so a
  UNC or extended Windows path can't slip through.
- **Untrusted input.** Labels from the network are stripped of control and
  bidirectional-override characters and capped at 40 characters. The Forge
  name from the offer goes through `sanitize_path_segment` before it names the
  received file. No path from the network is used until the archive has passed
  the import validation.

## Threat model

| Attacker                               | Outcome                                                                                                                                                                                                                               |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Passive on the Wi-Fi (records traffic) | Sees the advertisement (session id, device label), the archive size and the timing. Contents are encrypted, and the code cannot be recovered offline.                                                                                 |
| Active on the Wi-Fi, guesses the code  | One guess per connection, three per code, then the receiver stops. Success 3 in 10^6, and even then the receiver must Accept.                                                                                                         |
| Man in the middle                      | Cannot complete SPAKE2 with both sides without the code. Altered, dropped or injected frames fail the AEAD and end the transfer with nothing saved.                                                                                   |
| Fake receiver (spoofed advertisement)  | Without the code it cannot produce the receiver confirmation, so the sender sends nothing. A spoofed label can make a list confusing. Codes are per session, so the sender should pick the label shown on their own receiving device. |
| Denial of service                      | An attacker on the network can burn the three guesses, hold the single connection slot until the timeout, or spoof Refused frames before the keys exist. The cost is a retry with a new code.                                         |
| Someone who sees the code              | Can offer, but not deliver without the receiver's Accept.                                                                                                                                                                             |
| Malicious sender with the code         | Can deliver an archive after Accept. It then goes through the full import validation and preview, the same as a ZIP from anywhere.                                                                                                    |

Out of scope: a compromised device at either end, and traffic analysis of size
and timing.

## Platform notes

- **macOS and iOS** use the system Bonjour daemon through `dns_sd` (libSystem),
  which needs no multicast entitlement on iOS. iOS shows the Local Network
  prompt using `NSLocalNetworkUsageDescription`, and `NSBonjourServices` lists
  `_moldavite._tcp` (both in `gen/apple/project.yml`, the generated
  `Info.plist`, and `src-tauri/Info.plist` for macOS). A denial reaches the app
  as `kDNSServiceErr_PolicyDenied` and is shown as a request to allow Local
  Network in Settings → Privacy & Security. The service names a session host,
  `<id>.local.`, registered with this device's addresses. If no local address
  can be registered, receiving fails rather than letting Bonjour fall back to
  the computer's name. On Apple platforms sockets set
  `SO_NOSIGPIPE`, because the iOS app's entry point is not Rust's and SIGPIPE
  would otherwise end the app.
- **Windows and Linux** use `mdns-sd`, which publishes the session id as the
  host name, so no computer name goes out. Windows Defender Firewall asks the
  first time the receiver listens. If it is dismissed, receiving on that
  network fails (the sender sees "Couldn't reach"). Sending still works.
  Linux needs no Avahi. If another mDNS responder holds port 5353 exclusively,
  discovery may not work there.
- The receiver listens on IPv4 only, so an IPv6-only network is not
  supported. The sender tries IPv4 addresses before IPv6.
- The webview CSP gains only `ipc: http://ipc.localhost` in `connect-src`,
  as Tauri documents, so IPC uses its custom protocol rather than falling back
  to postMessage. It adds no network origin: all networking happens in Rust,
  and the webview only calls the `wifi_*` commands. Each command refuses any webview
  but `main`. Status never goes out as an app event, since Tauri delivers an
  event sent to one label to a `listen()` for any target in every webview.
  Instead the page opens one IPC channel and passes it to `wifi_watch` on each
  sheet mount. The command builds the channel from its id only after checking
  the caller is the main webview (on mobile, building it registers it for the
  life of the app), keeps a known channel once, and sends status only to such
  channels (the latest eight). Each status carries a
  revision, so the page never replaces newer status with an older snapshot or
  a late message. So another window or embedded webview can neither start a
  transfer nor read the code. Accept and Decline must quote the id of the
  offer on screen. A decision is taken only
  while that offer is showing, and only once, so nothing can pre-accept an
  offer the user hasn't seen. Scripts running in the main page itself are
  trusted. Moving consent into native UI would be the next step if that
  changed.
