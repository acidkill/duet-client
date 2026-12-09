use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use openssl::rand::rand_bytes;
use openssl::rsa::{Padding, Rsa};
use openssl::symm::{Cipher, decrypt, encrypt};
use rustix::time::{ClockId, clock_gettime};

use crate::{Mode, apple_usb};

const HEADER_SIZE: usize = 16;
const BLOCK_SIZE: usize = 16;
const MAX_FRAME: usize = 16_384;
const MAX_VIDEO: usize = 4 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_millis(3_500);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const OPTIONS: [u8; 16] = [0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 1];

pub fn probe() -> Result<()> {
    let (width, height) = DirectSession::connect()?.size;
    println!(
        "Duet Direct key acknowledged. Peer reported {width}x{height}. No media sent. No display session started."
    );
    Ok(())
}

pub struct DirectSession {
    socket: UnixStream,
    key: [u8; BLOCK_SIZE],
    pub size: (u32, u32),
    keepalive_seq: u32,
}

impl DirectSession {
    pub fn open_socket() -> Result<UnixStream> {
        Ok(UnixStream::from(apple_usb::connect()?))
    }

    pub fn connect() -> Result<Self> {
        negotiate(Self::open_socket()?)
    }

    pub fn prepare(&mut self, mode: Mode) -> Result<()> {
        // The ordinary host brackets display preparation with type 120.
        self.send_encrypted(120, &[])?;
        self.send_encrypted(120, &[])?;
        let mut settings = [0; 16];
        settings[..12].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0]);
        settings[15] = u8::from(mode == Mode::Clone);
        self.send_encrypted(196, &settings)?;
        self.refresh_display()
            .context("checking Direct display after setup")
    }

    pub fn refresh_display(&mut self) -> Result<()> {
        self.send_keepalive()?;
        let (header, body) = encrypted_reply(&mut self.socket, &self.key, MAX_FRAME)
            .context("receiving Direct display reply")?;
        ensure!(
            dimensions(header, &body)? == self.size,
            "Direct display dimensions changed"
        );
        Ok(())
    }

    pub fn send_video(&mut self, frame: &[u8]) -> Result<()> {
        ensure!(
            !frame.is_empty() && frame.len() <= MAX_VIDEO,
            "invalid Direct video frame size"
        );
        self.send_encrypted(200, frame)
            .context("sending Direct video")
    }

    pub fn send_keepalive(&mut self) -> Result<()> {
        let data = keepalive(&self.key, self.keepalive_seq)?;
        self.keepalive_seq = (self.keepalive_seq + 1) & 0x3fff_ffff;
        send(&mut self.socket, 164, &data).context("sending Direct keepalive")
    }

    pub fn socket_handle(&self) -> io::Result<UnixStream> {
        self.socket.try_clone()
    }

    pub fn drain(&self) -> io::Result<impl FnOnce() -> Result<()> + use<>> {
        let mut reader = self.socket_handle()?;
        let key = self.key;
        Ok(move || {
            loop {
                let ([marker, _, _, _], _) = encrypted_reply(&mut reader, &key, MAX_FRAME)
                    .context("reading Direct control replies")?;
                ensure!((1..=3).contains(&marker), "invalid Direct control frame");
            }
        })
    }

    fn send_encrypted(&mut self, kind: u32, body: &[u8]) -> Result<()> {
        let data = encrypted_packet(&self.key, 1, kind, 0, body)?;
        send(&mut self.socket, 164, &data)?;
        Ok(())
    }
}

pub fn negotiate(mut socket: UnixStream) -> Result<DirectSession> {
    socket.set_nonblocking(false)?;

    send(&mut socket, 167, &OPTIONS).context("sending Direct name request")?;
    let name = recv(&mut socket, 168, MAX_FRAME).context("receiving Direct name reply")?;
    ensure!(!name.is_empty(), "empty Direct name reply");

    send(&mut socket, 161, &OPTIONS).context("sending Direct connect request")?;
    let pem = recv(&mut socket, 162, MAX_FRAME).context("receiving Direct public key")?;
    let public = Rsa::public_key_from_pem(&pem)
        .or_else(|_| Rsa::public_key_from_pem_pkcs1(&pem))
        .map_err(|_| anyhow!("invalid Direct RSA public key"))?;
    ensure!(
        (2_048..=8_192).contains(&public.n().num_bits()),
        "invalid Direct RSA modulus size"
    );

    let mut key = [0; BLOCK_SIZE];
    rand_bytes(&mut key).map_err(|_| anyhow!("generating Direct session key failed"))?;
    // These algorithms and envelope fields are required by the legacy peer protocol.
    let mut envelope = vec![0; public.size() as usize];
    let size = public
        .public_encrypt(&key, &mut envelope, Padding::PKCS1)
        .map_err(|_| anyhow!("encrypting Direct session key failed"))?;
    send(&mut socket, 163, &envelope[..size]).context("sending Direct key envelope")?;

    let ([marker, kind, _, _], _) = encrypted_reply(&mut socket, &key, 1_024)
        .context("receiving Direct key acknowledgement")?;
    ensure!(
        marker == 1 && kind == 166,
        "unexpected Direct key acknowledgement"
    );

    let mut session = DirectSession {
        socket,
        key,
        size: (0, 0),
        keepalive_seq: 0,
    };
    session.send_keepalive()?;
    let (reply, body) = encrypted_reply(&mut session.socket, &session.key, MAX_FRAME)
        .context("receiving Direct display reply")?;
    session.size = dimensions(reply, &body)?;
    Ok(session)
}

fn keepalive(key: &[u8; BLOCK_SIZE], sequence: u32) -> Result<Vec<u8>> {
    let mut body = [0; 112];
    let now = clock_gettime(ClockId::Monotonic);
    let milliseconds = now.tv_sec as u64 * 1_000 + now.tv_nsec as u64 / 1_000_000;
    body[..8].copy_from_slice(&milliseconds.to_le_bytes());
    body[8..12].fill(0xff);
    body[12..16].copy_from_slice(&1_u32.to_le_bytes());
    encrypted_packet(key, 3, 102, 0x4000_0000 | sequence, &body)
}

fn encrypted_packet(
    key: &[u8; BLOCK_SIZE],
    marker: u32,
    kind: u32,
    channel: u32,
    body: &[u8],
) -> Result<Vec<u8>> {
    let mut plain = Vec::with_capacity(BLOCK_SIZE + HEADER_SIZE + body.len());
    plain.resize(BLOCK_SIZE, 0);
    rand_bytes(&mut plain).map_err(|_| anyhow!("generating Direct prefix failed"))?;
    plain.extend(encode_header([marker, kind, channel, body.len() as u32]));
    plain.extend_from_slice(body);
    encrypt(Cipher::aes_128_cbc(), key, Some(&[0; BLOCK_SIZE]), &plain)
        .map_err(|_| anyhow!("encrypting Direct packet failed"))
}

fn encrypted_reply(
    socket: &mut UnixStream,
    key: &[u8; BLOCK_SIZE],
    max_size: usize,
) -> Result<([u32; 4], Vec<u8>)> {
    let encrypted = recv(socket, 164, max_size)?;
    ensure!(
        encrypted.len() >= 3 * BLOCK_SIZE && encrypted.len().is_multiple_of(BLOCK_SIZE),
        "invalid Direct ciphertext length"
    );
    let mut plain = decrypt(
        Cipher::aes_128_cbc(),
        key,
        Some(&[0; BLOCK_SIZE]),
        &encrypted,
    )
    .map_err(|_| anyhow!("invalid Direct encrypted reply"))?;
    ensure!(
        plain.len() >= BLOCK_SIZE + HEADER_SIZE,
        "short Direct inner frame"
    );
    let header = decode_header(&plain[BLOCK_SIZE..BLOCK_SIZE + HEADER_SIZE]);
    let payload_offset = BLOCK_SIZE + HEADER_SIZE;
    ensure!(
        header[3] as usize == plain.len() - payload_offset,
        "invalid Direct inner payload length"
    );
    Ok((header, plain.split_off(payload_offset)))
}

fn dimensions([marker, kind, format, _]: [u32; 4], body: &[u8]) -> Result<(u32, u32)> {
    ensure!(
        (1..=3).contains(&marker) && kind == 103 && format >= 3 && body.len() >= 40,
        "unexpected Direct display capabilities"
    );
    let (width, height) = (word(body, 12), word(body, 16));
    ensure!(
        (1..=16_384).contains(&width)
            && (1..=16_384).contains(&height)
            && word(body, 32) as usize <= body.len() - 40,
        "invalid Direct display capabilities"
    );
    Ok((width, height))
}

fn encode_header(words: [u32; 4]) -> [u8; HEADER_SIZE] {
    let mut header = [0; HEADER_SIZE];
    for (chunk, value) in header.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        chunk.copy_from_slice(&value.to_be_bytes());
    }
    header
}

fn decode_header(bytes: &[u8]) -> [u32; 4] {
    std::array::from_fn(|index| word(bytes, index * 4))
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("validated field width"),
    )
}

fn send(socket: &mut UnixStream, kind: u32, body: &[u8]) -> io::Result<()> {
    let header = encode_header([1, kind, 0, body.len() as u32]);
    let deadline = Instant::now() + WRITE_TIMEOUT;
    for mut remaining in [header.as_slice(), body] {
        while !remaining.is_empty() {
            socket.set_write_timeout(Some(time_left(deadline)?))?;
            match socket.write(remaining) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(written) => remaining = &remaining[written..],
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }
    Ok(())
}

fn recv(socket: &mut UnixStream, expected_kind: u32, max_size: usize) -> Result<Vec<u8>> {
    let deadline = Instant::now() + READ_TIMEOUT;
    let mut header = [0; HEADER_SIZE];
    read_exact(socket, &mut header, deadline)?;
    let [marker, kind, _, size] = decode_header(&header);
    ensure!(
        marker == 1 && kind == expected_kind,
        "unexpected Direct reply framing"
    );
    ensure!(size as usize <= max_size, "invalid Direct reply length");
    let mut body = vec![0; size as usize];
    read_exact(socket, &mut body, deadline)?;
    Ok(body)
}

fn read_exact(
    socket: &mut UnixStream,
    mut remaining: &mut [u8],
    deadline: Instant,
) -> io::Result<()> {
    while !remaining.is_empty() {
        socket.set_read_timeout(Some(time_left(deadline)?))?;
        match socket.read(remaining) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(read) => remaining = &mut remaining[read..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn time_left(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

#[cfg(test)]
mod tests;
