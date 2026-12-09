use super::*;
use std::net::Shutdown;
use std::thread;

fn wire(words: [u32; 4]) -> Vec<u8> {
    words.into_iter().flat_map(u32::to_be_bytes).collect()
}

fn expect_message<const N: usize>(peer: &mut UnixStream, expected_type: u32) -> [u8; N] {
    let mut header = [0; 16];
    peer.read_exact(&mut header).unwrap();
    assert_eq!(&header[..], &wire([1, expected_type, 0, N as u32]));
    let mut body = [0; N];
    peer.read_exact(&mut body).unwrap();
    body
}

fn reply(peer: &mut UnixStream, kind: u32, body: &[u8]) {
    let mut packet = wire([1, kind, 0, body.len() as u32]);
    packet.extend_from_slice(body);
    peer.write_all(&packet).unwrap();
}

fn seal(key: &[u8], inner_header: [u32; 4], body: &[u8]) -> Vec<u8> {
    let mut plain = vec![0x42; 16];
    plain.extend(wire(inner_header));
    plain.extend_from_slice(body);
    encrypt(Cipher::aes_128_cbc(), key, Some(&[0; 16]), &plain).unwrap()
}

fn uptime_ms() -> u64 {
    let clock = clock_gettime(ClockId::Monotonic);
    clock.tv_sec as u64 * 1_000 + clock.tv_nsec as u64 / 1_000_000
}

fn expect_media_packet<const N: usize>(
    peer: &mut UnixStream,
    key: &[u8],
    header: [u32; 4],
) -> Vec<u8> {
    let bytes = expect_message::<N>(peer, 164);
    let clear = decrypt(Cipher::aes_128_cbc(), key, Some(&[0; 16]), &bytes).unwrap();
    assert_eq!(&clear[16..32], &wire(header));
    clear[32..].to_vec()
}

#[test]
fn direct_negotiation_exchanges_control_frames_then_closes_without_media() {
    direct_fixture(None);
}

#[test]
fn direct_sets_both_modes_and_sends_video_then_closes() {
    direct_fixture(Some(Mode::Clone));
    direct_fixture(Some(Mode::Extend));
}

const SAMPLE: [u8; 64] = [0x61; 64];

fn direct_fixture(mode: Option<Mode>) {
    let (client, mut peer) = UnixStream::pair().unwrap();
    let rsa = Rsa::generate(3_072).unwrap();
    let old_time = uptime_ms();
    let fake_ipad = thread::spawn(move || {
        peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        peer.set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let expected_options = [0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 1];
        assert_eq!(expect_message::<16>(&mut peer, 167), expected_options);
        reply(&mut peer, 168, &[0x31; 200]);
        assert_eq!(expect_message::<16>(&mut peer, 161), expected_options);
        reply(&mut peer, 162, &rsa.public_key_to_pem().unwrap());

        let rsa_ciphertext = expect_message::<384>(&mut peer, 163);
        let mut key = [0; 384];
        let count = rsa
            .private_decrypt(&rsa_ciphertext, &mut key, Padding::PKCS1)
            .unwrap();
        assert_eq!(count, 16);
        let key = &key[..count];
        reply(&mut peer, 164, &seal(key, [1, 166, 0, 18], &[0x19; 18]));

        let keepalive = expect_message::<160>(&mut peer, 164);
        let opened = decrypt(Cipher::aes_128_cbc(), key, Some(&[0; 16]), &keepalive).unwrap();
        assert_eq!(opened.len(), 144);
        assert_eq!(&opened[16..32], &wire([3, 102, 0x4000_0000, 112]));
        let timestamp = u64::from_le_bytes(opened[32..40].try_into().unwrap());
        assert!((old_time..=uptime_ms()).contains(&timestamp));
        assert_eq!(&opened[40..48], &[0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0]);
        assert_eq!(&opened[48..], &[0; 96]);

        let mut capabilities = [0; 441];
        capabilities[12..20].copy_from_slice(&wire([2360, 1640, 0, 0])[..8]);
        capabilities[32..36].copy_from_slice(&5_u32.to_be_bytes());
        let reply_bytes = seal(key, [3, 103, 2063, 441], &capabilities);
        assert_eq!(reply_bytes.len(), 480);
        reply(&mut peer, 164, &reply_bytes);

        if let Some(mode) = mode {
            let mut sequence = 0x4000_0001;
            if mode == Mode::Extend {
                expect_media_packet::<160>(&mut peer, key, [3, 102, sequence, 112]);
                reply(&mut peer, 164, &reply_bytes);
                sequence += 1;
            }
            for _ in 0..2 {
                assert!(expect_media_packet::<48>(&mut peer, key, [1, 120, 0, 0]).is_empty());
            }
            let settings = expect_media_packet::<64>(&mut peer, key, [1, 196, 0, 16]);
            let mirror = u8::from(mode == Mode::Clone);
            assert_eq!(
                settings,
                [0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, mirror]
            );
            expect_media_packet::<160>(&mut peer, key, [3, 102, sequence, 112]);
            reply(&mut peer, 164, &reply_bytes);
            let frame = expect_media_packet::<112>(&mut peer, key, [1, 200, 0, 64]);
            assert_eq!(frame, SAMPLE);
            expect_media_packet::<160>(&mut peer, key, [3, 102, sequence + 1, 112]);
        }
        assert_eq!(peer.read(&mut [0]).unwrap(), 0, "unexpected client packet");
    });

    let result = negotiate(client).and_then(|mut session| {
        if let Some(mode) = mode {
            if mode == Mode::Extend {
                session.refresh_display()?;
            }
            session.prepare(mode)?;
            session.send_video(&SAMPLE)?;
            session.send_keepalive()?;
        }
        Ok(session.size)
    });
    fake_ipad.join().unwrap();
    assert_eq!(result.unwrap(), (2360, 1640));
}

#[test]
fn direct_drains_a_control_frame_before_reporting_usb_eof() {
    let (socket, mut peer) = UnixStream::pair().unwrap();
    let key = [0xfa; 16];
    let session = DirectSession {
        socket,
        key,
        size: (2360, 1640),
        keepalive_seq: 1,
    };
    reply(&mut peer, 164, &seal(&key, [3, 103, 2063, 40], &[0; 40]));
    drop(peer);

    let err = session.drain().unwrap()().unwrap_err();
    assert_eq!(
        err.downcast_ref::<io::Error>().unwrap().kind(),
        io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn direct_rejects_wrong_outer_fields_and_short_or_oversized_frames() {
    for (header, body, expected) in [
        (vec![0, 0], vec![], "unexpected end of file"),
        (wire([1, 168, 0, 4]), vec![1], "unexpected end of file"),
        (
            wire([2, 168, 0, 0]),
            vec![],
            "unexpected Direct reply framing",
        ),
        (
            wire([1, 162, 0, 0]),
            vec![],
            "unexpected Direct reply framing",
        ),
        (
            wire([1, 168, 0, 16_385]),
            vec![],
            "invalid Direct reply length",
        ),
    ] {
        let (mut client, mut peer) = UnixStream::pair().unwrap();
        peer.write_all(&header).unwrap();
        peer.write_all(&body).unwrap();
        peer.shutdown(Shutdown::Write).unwrap();
        let result = recv(&mut client, 168, MAX_FRAME);
        assert_eq!(result.unwrap_err().to_string(), expected);
    }
}

#[test]
fn direct_bounds_encrypted_and_display_payloads() {
    let key = [0x8f; 16];
    for (body, reason) in [
        (vec![0; 47], "invalid Direct ciphertext length"),
        (
            seal(&key, [1, 166, 0, 2], &[0; 18]),
            "invalid Direct inner payload length",
        ),
    ] {
        let (mut client, mut peer) = UnixStream::pair().unwrap();
        reply(&mut peer, 164, &body);
        assert_eq!(
            encrypted_reply(&mut client, &key, MAX_FRAME)
                .unwrap_err()
                .to_string(),
            reason
        );
    }

    let mut body = [0; 40];
    let display = [3, 103, 3, 40];
    assert!(dimensions(display, &body[..39]).is_err());
    assert!(dimensions(display, &body).is_err());
    body[12..16].copy_from_slice(&16_384_u32.to_be_bytes());
    body[16..20].copy_from_slice(&1_u32.to_be_bytes());
    assert!(dimensions([3, 103, 2, 40], &body).is_err());
    assert!(dimensions([3, 102, 3, 40], &body).is_err());
    assert_eq!(dimensions(display, &body).unwrap(), (16_384, 1));
    body[32..36].copy_from_slice(&1_u32.to_be_bytes());
    assert!(dimensions(display, &body).is_err());
}

#[test]
fn direct_partial_read_cannot_wait_without_a_deadline() {
    let (mut client, mut peer) = UnixStream::pair().unwrap();
    peer.write_all(&[1]).unwrap();
    let result = read_exact(
        &mut client,
        &mut [0; 2],
        Instant::now() + Duration::from_millis(20),
    );
    assert!(matches!(
        result.unwrap_err().kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ));
}
