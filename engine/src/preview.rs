use std::future::poll_fn;
use std::net::Shutdown as NetShutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::pin::Pin;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{env, io};

use anyhow::{Context, Result, bail, ensure};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, Session};
use futures_util::{StreamExt, pin_mut};
use serde_json::Value;
use tokio::io::{AsyncRead, ReadBuf};
use tokio::process::{Child, Command as AsyncCommand};
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

use crate::{
    Mode, Shutdown, direct::DirectSession, direct_video::AvcFrames, stock_portal::StockPortal,
};

pub async fn run(mode: Mode) -> Result<()> {
    let mut shutdown = Shutdown::new()?;
    ensure!(
        env::var_os("WAYLAND_DISPLAY").is_some(),
        "preview requires a Wayland session"
    );
    let monitor = match mode {
        Mode::Clone => None,
        Mode::Extend => Some(OwnedOutput::create(None)?),
    };
    if let Some(output) = &monitor {
        eprintln!("Created temporary Hyprland output {}.", output.name);
    }
    let result = capture(&mut shutdown, monitor.as_ref()).await;
    if let Some(monitor) = monitor {
        let cleanup = monitor.remove();
        if let Err(ref err) = cleanup {
            eprintln!("duet-engine: {err:#}");
        }
        result.and(cleanup)
    } else {
        result
    }
}

async fn capture(shutdown: &mut Shutdown, monitor: Option<&OwnedOutput>) -> Result<()> {
    let mut capture_portal = CapturePortal::default();
    let mut viewer = None;
    let result = tokio::select! {
        biased;
        _ = shutdown.wait() => Ok(()),
        result = async {
            let (portal, session) = capture_portal.open(monitor.is_some()).await?;
            show(portal, session, monitor, &mut viewer).await
        } => result,
    };
    let viewer_cleanup = match viewer {
        Some(mut child) => {
            async {
                if child.try_wait()?.is_none() {
                    child.kill().await?;
                }
                Ok::<_, io::Error>(())
            }
            .await
        }
        None => Ok(()),
    };
    let portal_cleanup = capture_portal.close().await;
    result
        .and(viewer_cleanup.context("ending the preview viewer"))
        .and(portal_cleanup)
}

pub async fn stream(
    mode: Mode,
    mut cancel: oneshot::Receiver<()>,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    ensure!(
        env::var_os("WAYLAND_DISPLAY").is_some(),
        "screen streaming requires a Wayland session"
    );
    stream_portal(mode, &mut cancel, ready).await
}

async fn stream_portal(
    mode: Mode,
    cancel: &mut oneshot::Receiver<()>,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    let mut capture_portal = CapturePortal::default();
    let mut startup = UsbStartup::default();
    let mut monitor = None;
    let mut workers = None;
    let mut result = tokio::select! {
        biased;
        _ = &mut *cancel => Ok(()),
        result = async {
            let (portal, session) = capture_portal.open(mode == Mode::Extend).await?;
            let closing = session.receive_closed().await?;
            pin_mut!(closing);
            tokio::select! {
                biased;
                _ = closing.next() => Ok(()),
                result = async {
                    let direct = if mode == Mode::Extend {
                        let direct = startup.connect().await?;
                        monitor = Some(OwnedOutput::create(Some(video_size(direct.size)))?);
                        Some(direct)
                    } else {
                        None
                    };
                    let selection = select_source(portal, session, monitor.as_ref(), true);
                    pin_mut!(selection);
                    let ((fd, target), direct) = if let Some(mut direct) = direct {
                        loop {
                            tokio::select! {
                                biased;
                                picked = &mut selection => break (picked?, direct),
                                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                                    // Only display metadata is exchanged before consent.
                                    direct = startup.with_direct(direct, DirectSession::refresh_display).await?;
                                }
                            }
                        }
                    } else {
                        (selection.await?, startup.connect().await?)
                    };
                    let direct = startup.with_direct(direct, move |peer| peer.prepare(mode)).await?;
                    workers.insert(StreamWorkers::start(fd, &target, direct, mode, ready)?).wait().await
                } => result,
            }
        } => result,
    };
    let startup_cleanup = startup.stop().await;
    let cleanup = match workers {
        Some(mut workers) => {
            let cleanup = workers.stop().await;
            if result.is_err()
                && let Some(diagnostic) = workers.encoder_log.message()
            {
                result = result.context(format!("GStreamer stderr: {diagnostic}"));
            }
            cleanup
        }
        None => Ok(()),
    };
    let portal_cleanup = capture_portal.close().await;
    let output_cleanup = match monitor {
        Some(output) => output.remove(),
        None => Ok(()),
    };
    result
        .and(startup_cleanup)
        .and(cleanup)
        .and(portal_cleanup)
        .and(output_cleanup)
}

// Keep the blocking jobs out of the cancellable portal future so Stop can join them.
#[derive(Default)]
struct UsbStartup {
    opening: Option<JoinHandle<Result<UnixStream>>>,
    exchanging: Option<(UnixStream, JoinHandle<Result<DirectSession>>)>,
}

impl UsbStartup {
    async fn open(
        &mut self,
        open: impl FnOnce() -> Result<UnixStream> + Send + 'static,
    ) -> Result<UnixStream> {
        let result = self.opening.insert(tokio::task::spawn_blocking(open)).await;
        self.opening = None;
        result.context("joining the Apple USB transport open")?
    }

    async fn connect(&mut self) -> Result<DirectSession> {
        let socket = self.open(DirectSession::open_socket).await?;
        self.negotiate(socket).await
    }

    async fn negotiate(&mut self, socket: UnixStream) -> Result<DirectSession> {
        self.exchange(socket.try_clone()?, move || {
            crate::direct::negotiate(socket)
        })
        .await
    }

    async fn with_direct(
        &mut self,
        mut direct: DirectSession,
        exchange: impl FnOnce(&mut DirectSession) -> Result<()> + Send + 'static,
    ) -> Result<DirectSession> {
        self.exchange(direct.socket_handle()?, move || {
            exchange(&mut direct)?;
            Ok(direct)
        })
        .await
    }

    async fn exchange(
        &mut self,
        shutdown: UnixStream,
        exchange: impl FnOnce() -> Result<DirectSession> + Send + 'static,
    ) -> Result<DirectSession> {
        let task = tokio::task::spawn_blocking(exchange);
        let result = (&mut self.exchanging.insert((shutdown, task)).1).await;
        self.exchanging = None;
        result.context("joining the Direct exchange")?
    }

    async fn stop(&mut self) -> Result<()> {
        if let Some((socket, task)) = self.exchanging.take() {
            let _ = socket.shutdown(NetShutdown::Both);
            let _ = task.await.context("joining cancelled Direct exchange")?;
        }
        if let Some(task) = self.opening.take() {
            // Before libusbmuxd returns the descriptor there is no socket to interrupt.
            // Joining drops the issued socket without ever starting Direct negotiation.
            let _ = task.await.context("joining cancelled Apple USB open")?;
        }
        Ok(())
    }
}

const ENCODER_STDERR_LIMIT: usize = 2048;

#[derive(Clone, Default)]
struct EncoderLog(Arc<Mutex<Vec<u8>>>);

impl EncoderLog {
    async fn collect(&self, mut stderr: impl AsyncRead + Unpin) {
        let mut chunk = [0; 512];
        loop {
            let mut read = ReadBuf::new(&mut chunk);
            if poll_fn(|cx| Pin::new(&mut stderr).poll_read(cx, &mut read))
                .await
                .is_err()
                || read.filled().is_empty()
            {
                break;
            }
            let mut tail = self.0.lock().expect("encoder stderr lock");
            let excess = (tail.len() + read.filled().len()).saturating_sub(ENCODER_STDERR_LIMIT);
            tail.drain(..excess);
            tail.extend_from_slice(read.filled());
        }
    }

    fn message(&self) -> Option<String> {
        let tail = self.0.lock().expect("encoder stderr lock");
        let safe = String::from_utf8_lossy(&tail)
            .chars()
            .filter(|ch| !ch.is_control() || ch.is_ascii_whitespace())
            .collect::<String>();
        let message = safe.split_whitespace().collect::<Vec<_>>().join(" ");
        (!message.is_empty()).then_some(message)
    }
}

struct StreamWorkers {
    encoder: Child,
    encoder_log: EncoderLog,
    stderr_reader: JoinHandle<()>,
    socket: UnixStream,
    capture_pipe: UnixStream,
    jobs: JoinSet<Result<()>>,
}

impl StreamWorkers {
    fn start(
        fd: OwnedFd,
        target: &str,
        mut direct: DirectSession,
        mode: Mode,
        ready: oneshot::Sender<()>,
    ) -> Result<Self> {
        const KEEPALIVE: Duration = Duration::from_secs(1);
        const FRAME_TIMEOUT: Duration = Duration::from_secs(4);
        let (width, height) = video_size(direct.size);
        let socket = direct.socket_handle()?;
        let drain = direct.drain()?;
        let (frames, stdout) = UnixStream::pair()?;
        let capture_pipe = frames.try_clone()?;
        let mut encoder = AsyncCommand::new("gst-launch-1.0")
            .args(encoder_args(target, width, height))
            .stdin(Stdio::from(fd))
            .stdout(Stdio::from(OwnedFd::from(stdout)))
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("starting the GStreamer AVC encoder")?;
        let stderr = encoder.stderr.take().context("opening GStreamer stderr")?;
        let encoder_log = EncoderLog::default();
        let stderr_reader = tokio::spawn({
            let log = encoder_log.clone();
            async move { log.collect(stderr).await }
        });

        let mut jobs = JoinSet::new();
        let (output, input) = sync_channel(1);
        jobs.spawn_blocking(move || {
            let mut reader = AvcFrames::new(frames, width, height, mode == Mode::Clone)?;
            while let Some(frame) = reader.next_frame()? {
                if output.send(frame).is_err() {
                    return Ok(());
                }
            }
            bail!("the GStreamer AVC stream ended");
        });
        jobs.spawn_blocking(move || {
            let mut ready = Some(ready);
            let mut keepalive = Instant::now() + KEEPALIVE;
            let mut frame_timeout = Instant::now() + FRAME_TIMEOUT;
            loop {
                let now = Instant::now();
                ensure!(now < frame_timeout, "the GStreamer AVC stream stalled");
                if now >= keepalive {
                    direct.send_keepalive()?;
                    keepalive = Instant::now() + KEEPALIVE;
                }
                match input.recv_timeout(
                    keepalive
                        .min(frame_timeout)
                        .saturating_duration_since(Instant::now()),
                ) {
                    Ok(frame) => {
                        direct.send_video(&frame)?;
                        frame_timeout = Instant::now() + FRAME_TIMEOUT;
                        if let Some(ready) = ready.take() {
                            let _ = ready.send(());
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => bail!("the AVC producer disconnected"),
                }
            }
        });
        jobs.spawn_blocking(drain);
        Ok(Self {
            encoder,
            encoder_log,
            stderr_reader,
            socket,
            capture_pipe,
            jobs,
        })
    }

    async fn wait(&mut self) -> Result<()> {
        tokio::select! {
            result = self.jobs.join_next() => {
                result.context("no Direct streaming workers")???;
                bail!("a Direct streaming worker stopped");
            }
            status = self.encoder.wait() => bail!("the GStreamer encoder exited with {}", status?),
        }
    }

    fn close_pipes(&self) {
        let _ = self.socket.shutdown(NetShutdown::Both);
        let _ = self.capture_pipe.shutdown(NetShutdown::Both);
    }

    async fn stop(&mut self) -> Result<()> {
        self.close_pipes();
        let encoder = match self.encoder.try_wait() {
            Ok(Some(_)) => Ok(()),
            _ => timeout(Duration::from_secs(2), self.encoder.kill())
                .await
                .context("waiting for the GStreamer encoder to stop")
                .and_then(|result| result.context("ending the GStreamer encoder")),
        };
        while self.jobs.join_next().await.is_some() {}
        if timeout(Duration::from_millis(250), &mut self.stderr_reader)
            .await
            .is_err()
        {
            self.stderr_reader.abort();
        }
        encoder
    }
}

impl Drop for StreamWorkers {
    fn drop(&mut self) {
        self.close_pipes();
        self.stderr_reader.abort();
    }
}

fn video_size((width, height): (u32, u32)) -> (u32, u32) {
    let scale = width.max(height);
    let long_edge = scale.clamp(2, 2560);
    let even = |edge: u32| ((edge * long_edge / scale) & !1).max(2);
    (even(width), even(height))
}

fn encoder_args(target: &str, width: u32, height: u32) -> Vec<String> {
    // Keep roughly the former bitrate per pixel, up to eight megabits per second.
    let bitrate = (width * height / 400).clamp(2500, 8000);
    // Repeat unchanged frames so AVC access-unit lookahead does not stall on a static desktop.
    [
        "-q",
        "pipewiresrc", "fd=0", target, "keepalive-time=250", "!",
        "videoconvert", "!", "videoscale", "add-borders=true", "!", "videorate", "!",
        &format!("video/x-raw,format=I420,width={width},height={height},framerate=15/1,pixel-aspect-ratio=1/1"), "!",
        "x264enc", "tune=zerolatency", "speed-preset=ultrafast", "aud=true", "bframes=0",
        "byte-stream=true", "key-int-max=15", &format!("bitrate={bitrate}"), "!",
        "h264parse", "config-interval=-1", "!", "video/x-h264,stream-format=byte-stream,alignment=au",
        "!", "fdsink", "fd=1", "sync=false",
    ]
    .map(str::to_owned)
    .into()
}

fn physical_connector(entry: &str, selected: &str) -> bool {
    !selected.starts_with("Virtual-")
        && !selected.starts_with("Writeback-")
        && entry.split_once('-').is_some_and(|(card, connector)| {
            connector == selected
                && card.strip_prefix("card").is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                })
        })
}

fn verify_physical_output(selected: Option<&str>) -> Result<()> {
    let selected = selected.context("the portal did not identify the selected physical monitor")?;
    let connected = std::fs::read_dir("/sys/class/drm")
        .context("checking physical monitor connectors")?
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| physical_connector(name, selected))
                && std::fs::read_to_string(entry.path().join("status"))
                    .is_ok_and(|status| status.trim() == "connected")
        });
    ensure!(
        connected,
        "the portal selection was not a connected physical monitor"
    );
    Ok(())
}

#[derive(Default)]
struct CapturePortal {
    stock: Option<StockPortal>,
    session: Option<(Screencast, Session<Screencast>)>,
}

impl CapturePortal {
    async fn open(&mut self, extend: bool) -> Result<&(Screencast, Session<Screencast>)> {
        if extend {
            self.stock = StockPortal::for_extend()?;
        }
        let portal = match &mut self.stock {
            Some(stock) => stock.start().await?,
            None => Screencast::new()
                .await
                .context("opening the desktop ScreenCast portal")?,
        };
        let session = portal
            .create_session(Default::default())
            .await
            .context("creating the capture session")?;
        Ok(self.session.insert((portal, session)))
    }

    async fn close(self) -> Result<()> {
        if let Some((_, session)) = self.session {
            // A revoked portal may already have removed its session object.
            let _ = timeout(Duration::from_secs(2), session.close()).await;
        }
        match self.stock {
            Some(stock) => stock.close().await,
            None => Ok(()),
        }
    }
}

async fn select_source(
    portal: &Screencast,
    session: &Session<Screencast>,
    monitor: Option<&OwnedOutput>,
    streaming: bool,
) -> Result<(OwnedFd, String)> {
    let mut options = SelectSourcesOptions::default()
        .set_sources(SourceType::MONITOR)
        .set_multiple(false)
        .set_persist_mode(PersistMode::DoNot);
    if portal
        .available_cursor_modes()
        .await
        .is_ok_and(|modes| modes.contains(CursorMode::EMBEDDED))
    {
        options = options.set_cursor_mode(CursorMode::EMBEDDED);
    }
    portal.select_sources(session, options).await?.response()?;
    if let Some(monitor) = monitor {
        eprintln!(
            "In the system screen-sharing picker, select {}.",
            monitor.name
        );
    } else {
        eprintln!("Select the physical monitor in the system screen-sharing picker.");
    }

    let response = portal
        .start(session, None, Default::default())
        .await?
        .response()?;
    let [stream] = response.streams() else {
        anyhow::bail!("the ScreenCast portal did not return a single monitor");
    };
    ensure!(
        stream
            .source_type()
            .is_none_or(|source| source == SourceType::MONITOR),
        "the selected ScreenCast source was not a monitor"
    );
    if let Some(monitor) = monitor {
        verify_owned_output(&monitor.name, stream.mapping_id())?;
        ensure!(
            monitor.layout_matches()?,
            "temporary monitor geometry changed during selection"
        );
    } else if streaming {
        verify_physical_output(stream.mapping_id())?;
    }

    let fd = portal
        .open_pipe_wire_remote(session, Default::default())
        .await?;
    let target = match stream.pipewire_serial() {
        Some(serial) => format!("target-object={serial}"),
        None => format!("path={}", stream.pipe_wire_node_id()),
    };
    Ok((fd, target))
}

async fn show(
    portal: &Screencast,
    session: &Session<Screencast>,
    monitor: Option<&OwnedOutput>,
    viewer: &mut Option<Child>,
) -> Result<()> {
    let closed = session.receive_closed().await?;
    pin_mut!(closed);
    let (fd, target) = tokio::select! {
        biased;
        _ = closed.next() => return Ok(()),
        result = select_source(portal, session, monitor, false) => result?,
    };
    // Pass the portal-scoped PipeWire connection without opening an unrestricted remote.
    let child = AsyncCommand::new("gst-launch-1.0")
        .args([
            "-q",
            "pipewiresrc",
            "fd=0",
            &target,
            "!",
            "videoconvert",
            "!",
            "waylandsink",
            "sync=false",
        ])
        .stdin(Stdio::from(fd))
        .kill_on_drop(true)
        .spawn()
        .context("starting the GStreamer preview (pipewiresrc and waylandsink required)")?;
    let child = viewer.insert(child);
    tokio::select! {
        status = child.wait() => {
            let status = status?;
            ensure!(status.success(), "the GStreamer preview ended with {status}");
        }
        _ = closed.next() => {}
    }
    Ok(())
}

fn verify_owned_output(expected: &str, selected: Option<&str>) -> Result<()> {
    ensure!(
        selected == Some(expected),
        "the portal did not identify {expected} as the selected monitor; capture was stopped"
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Rect {
    fn from_origin(left: i32, top: i32, width: i32, height: i32) -> Option<Self> {
        (width > 0 && height > 0).then_some(Self {
            left,
            top,
            right: left.checked_add(width)?,
            bottom: top.checked_add(height)?,
        })
    }

    fn overlaps(self, other: Self) -> bool {
        self.left < other.right
            && self.right > other.left
            && self.top < other.bottom
            && self.bottom > other.top
    }
}

fn logical_bounds(monitor: &Value) -> Option<Rect> {
    let mut width = i32::try_from(monitor["width"].as_i64()?).ok()?;
    let mut height = i32::try_from(monitor["height"].as_i64()?).ok()?;
    let scale = monitor["scale"].as_f64()?;
    let transform = monitor["transform"].as_u64()?;
    if scale <= 0.0 || transform > 7 {
        return None;
    }
    // Hyprland 0.57 reports unrotated pixels and rounds transformed logical dimensions.
    if transform % 2 == 1 {
        std::mem::swap(&mut width, &mut height);
    }
    let logical = |pixels: i32| (f64::from(pixels) / scale).round();
    let (width, height) = (logical(width), logical(height));
    if width > f64::from(i32::MAX) || height > f64::from(i32::MAX) {
        return None;
    }
    Rect::from_origin(
        i32::try_from(monitor["x"].as_i64()?).ok()?,
        i32::try_from(monitor["y"].as_i64()?).ok()?,
        width as i32,
        height as i32,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExtendLayout {
    pixels: (u32, u32),
    scale: u32,
    bounds: Rect,
}

impl ExtendLayout {
    fn choose(monitors: &[Value], (width, height): (u32, u32)) -> Option<Self> {
        // Use a whole HiDPI scale when the native canvas has ample, even pixels.
        let scale =
            if width.min(height) >= 1000 && width.is_multiple_of(2) && height.is_multiple_of(2) {
                2
            } else {
                1
            };
        let logical_width = i32::try_from(width / scale).ok()?;
        let logical_height = i32::try_from(height / scale).ok()?;
        let active = monitors
            .iter()
            .filter(|monitor| monitor["disabled"] == false && monitor["mirrorOf"] == "none")
            .filter_map(|monitor| logical_bounds(monitor).map(|bounds| (monitor, bounds)))
            .collect::<Vec<_>>();
        active
            .iter()
            .filter(|(monitor, _)| {
                monitor["dpmsStatus"] == true && monitor["hardwareDetails"]["backend"] == "drm"
            })
            .filter_map(|(anchor, bounds)| {
                [
                    Rect::from_origin(bounds.left, bounds.bottom, logical_width, logical_height),
                    Rect::from_origin(bounds.right, bounds.top, logical_width, logical_height),
                ]
                .into_iter()
                .flatten()
                .find(|next| !active.iter().any(|(_, occupied)| next.overlaps(*occupied)))
                .map(|next| (anchor, next))
            })
            .min_by_key(|(anchor, _)| {
                (
                    anchor["focused"] != true,
                    anchor["id"].as_i64(),
                    anchor["name"].as_str(),
                )
            })
            .map(|(_, bounds)| Self {
                pixels: (width, height),
                scale,
                bounds,
            })
    }

    fn rule(self, name: &str) -> String {
        let (width, height) = self.pixels;
        let Rect { left, top, .. } = self.bounds;
        let scale = self.scale;
        format!(
            r#"hl.monitor({{ output = "{name}", mode = "{width}x{height}@60", position = "{left}x{top}", scale = {scale}, transform = 0 }})"#
        )
    }

    fn matches(self, output: &Value) -> bool {
        output["width"] == self.pixels.0
            && output["height"] == self.pixels.1
            && output["scale"].as_f64() == Some(f64::from(self.scale))
            && output["transform"] == 0
            && output["disabled"] == false
            && output["mirrorOf"] == "none"
            && output["hardwareDetails"]["backend"] == "headless"
            && logical_bounds(output) == Some(self.bounds)
    }
}

struct OwnedOutput {
    signature: String,
    name: String,
    layout: Option<ExtendLayout>,
    armed: bool,
}

impl OwnedOutput {
    fn create(pixels: Option<(u32, u32)>) -> Result<Self> {
        let signature =
            env::var("HYPRLAND_INSTANCE_SIGNATURE").context("extend requires Hyprland")?;
        ensure!(!signature.is_empty(), "extend requires Hyprland");
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let name = format!("Duet-{}-{nonce:x}", std::process::id());
        let mut output = Self {
            signature,
            name,
            layout: None,
            armed: false,
        };
        let monitors = output.monitors()?;
        ensure!(
            !monitors
                .iter()
                .any(|entry| entry["name"].as_str() == Some(&output.name)),
            "a monitor already has the proposed temporary output name"
        );
        if let Some(pixels) = pixels {
            let layout = ExtendLayout::choose(&monitors, pixels)
                .context("no free space below or to the right of an active physical monitor")?;
            let lua = layout.rule(&output.name);
            let response = output.hyprctl(&["eval", &lua])?;
            ensure!(
                String::from_utf8_lossy(&response).trim() == "ok",
                "Hyprland rejected the temporary monitor geometry"
            );
            output.layout = Some(layout);
        }
        output.armed = true;
        output.run_output_command(&["create", "headless", &output.name])?;
        if output.layout.is_some() {
            // Runtime monitor changes can be applied on the compositor's next refresh.
            for attempt in 0..5 {
                if output.layout_matches()? {
                    return Ok(output);
                }
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            bail!("Hyprland did not apply the requested temporary monitor geometry");
        }
        ensure!(
            output.exists()?,
            "Hyprland did not register the temporary headless output"
        );
        Ok(output)
    }

    fn monitors(&self) -> Result<Vec<Value>> {
        let result = self.hyprctl(&["-j", "monitors", "all"])?;
        serde_json::from_slice(&result).context("parsing the Hyprland monitor list")
    }

    fn exists(&self) -> Result<bool> {
        Ok(self
            .monitors()?
            .iter()
            .any(|entry| entry["name"].as_str() == Some(&self.name)))
    }

    fn layout_matches(&self) -> Result<bool> {
        let Some(layout) = self.layout else {
            return Ok(true);
        };
        Ok(self
            .monitors()?
            .iter()
            .any(|entry| entry["name"].as_str() == Some(&self.name) && layout.matches(entry)))
    }

    fn hyprctl(&self, args: &[&str]) -> Result<Vec<u8>> {
        let result = Command::new("timeout")
            .args(["--kill-after=1s", "2s", "hyprctl", "-i", &self.signature])
            .args(args)
            .output()
            .context("calling hyprctl")?;
        ensure!(
            result.status.success(),
            "hyprctl {args:?} failed: {} {}",
            String::from_utf8_lossy(&result.stdout).trim(),
            String::from_utf8_lossy(&result.stderr).trim()
        );
        Ok(result.stdout)
    }

    fn run_output_command(&self, args: &[&str]) -> Result<()> {
        let request = ["output"]
            .into_iter()
            .chain(args.iter().copied())
            .collect::<Vec<_>>();
        let response = self.hyprctl(&request)?;
        let response = String::from_utf8_lossy(&response);
        ensure!(
            response.trim() == "ok",
            "hyprctl {request:?}: {}",
            response.trim()
        );
        Ok(())
    }

    fn remove(mut self) -> Result<()> {
        self.cleanup()
    }

    fn cleanup(&mut self) -> Result<()> {
        if self.armed {
            if self.exists()? {
                self.run_output_command(&["remove", &self.name])?;
                ensure!(
                    !self.exists()?,
                    "Hyprland did not remove the temporary monitor {}",
                    self.name
                );
            }
            self.armed = false;
        }
        Ok(())
    }
}

impl Drop for OwnedOutput {
    fn drop(&mut self) {
        if let Err(err) = self.cleanup() {
            eprintln!(
                "duet-engine: could not remove temporary output {}: {err:#}",
                self.name
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[tokio::test]
    async fn cancelled_usb_open_joins_before_releasing_the_socket() {
        let (socket, mut peer) = UnixStream::pair().unwrap();
        let (entered, starting) = oneshot::channel();
        let (release, waiting) = sync_channel(0);
        let mut startup = UsbStartup::default();
        tokio::select! {
            result = startup.open(move || {
                entered.send(()).unwrap();
                waiting.recv().unwrap();
                Ok(socket)
            }) => panic!("USB opening finished early: {result:?}"),
            result = starting => result.unwrap(),
        }

        let mut stop = std::pin::pin!(startup.stop());
        assert!(futures_util::poll!(&mut stop).is_pending());
        release.send(()).unwrap();
        stop.await.unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    #[tokio::test]
    async fn cancelled_direct_negotiation_interrupts_the_peer_and_joins() {
        let (socket, mut peer) = UnixStream::pair().unwrap();
        let (entered, starting) = oneshot::channel();
        let peer = tokio::task::spawn_blocking(move || {
            peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut request = [0; 32];
            peer.read_exact(&mut request).unwrap();
            assert_eq!(&request[..8], &[0, 0, 0, 1, 0, 0, 0, 167]);
            entered.send(()).unwrap();
            peer.read(&mut [0]).unwrap()
        });
        let mut startup = UsbStartup::default();
        tokio::select! {
            _ = startup.negotiate(socket) => panic!("Direct negotiation finished early"),
            result = starting => result.unwrap(),
        }

        timeout(Duration::from_secs(1), startup.stop())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            peer.await.unwrap(),
            0,
            "Direct sent more traffic after cancellation"
        );
    }

    #[tokio::test]
    async fn encoder_log_keeps_a_bounded_clean_stderr_tail() {
        let log = EncoderLog::default();
        let mut input = vec![b'x'; ENCODER_STDERR_LIMIT * 3];
        input.extend_from_slice(b"\nERROR: pipeline stopped\x00\n  reason: not-negotiated\n");
        log.collect(input.as_slice()).await;
        assert_eq!(log.0.lock().unwrap().len(), ENCODER_STDERR_LIMIT);
        let message = log.message().unwrap();
        assert!(message.ends_with("ERROR: pipeline stopped reason: not-negotiated"));
        assert!(!message.contains('\0'));
    }

    #[tokio::test]
    #[ignore = "requires gst-launch-1.0 with rawvideoparse, x264enc and h264parse"]
    async fn sparse_encoder_releases_first_avc_bundle_after_repeated_buffer() {
        use std::io::Write;

        // The two identical 4 fps samples model a raw frame and its 250 ms
        // PipeWire repeat. Keep stdin open so EOS cannot flush the pipeline.
        let mut args = encoder_args("target-object=unused", 64, 64);
        args.splice(
            1..6,
            [
                "fdsrc",
                "fd=0",
                "blocksize=6144",
                "!",
                "rawvideoparse",
                "format=i420",
                "width=64",
                "height=64",
                "framerate=4/1",
                "!",
            ]
            .map(str::to_owned),
        );
        let (mut input, stdin) = UnixStream::pair().unwrap();
        input
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let (frames, stdout) = UnixStream::pair().unwrap();
        let _keep_reader_open = frames.try_clone().unwrap();
        let mut encoder = AsyncCommand::new("python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/capture-first-frame.py"
            ))
            .args(args)
            .stdin(Stdio::from(OwnedFd::from(stdin)))
            .stdout(Stdio::from(OwnedFd::from(stdout)))
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stderr = encoder.stderr.take().unwrap();
        let log = EncoderLog::default();
        let stderr_reader = tokio::spawn({
            let log = log.clone();
            async move { log.collect(stderr).await }
        });
        let mut first_frame = tokio::task::spawn_blocking(move || {
            AvcFrames::new(frames, 64, 64, false).unwrap().next_frame()
        });

        let mut raw = vec![16; 64 * 64 * 3 / 2];
        raw[64 * 64..].fill(128);
        input.write_all(&raw).unwrap();
        assert!(
            timeout(Duration::from_millis(300), &mut first_frame)
                .await
                .is_err(),
            "one raw buffer unexpectedly produced an AVC bundle"
        );

        input.write_all(&raw).unwrap();
        let bundle = timeout(Duration::from_secs(3), &mut first_frame)
            .await
            .expect("repeated raw buffer did not produce an AVC bundle")
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(&bundle[4..12], &[0, 0, 0, 64, 0, 0, 0, 64]);

        encoder.kill().await.unwrap();
        timeout(Duration::from_secs(2), stderr_reader)
            .await
            .unwrap()
            .unwrap();
        let counts = log.message().unwrap();
        println!("{counts}");
        let (rate, avc) = counts
            .strip_prefix("Duet capture trace available=true raw_buffers=2 rate_buffers=")
            .and_then(|rest| rest.split_once(" avc_units="))
            .expect("count-only output from the encoder wrapper");
        assert!(rate.parse::<u64>().unwrap() >= 2);
        assert!(avc.parse::<u64>().unwrap() >= 2);
        assert!(!counts.contains("GST_SCHEDULING"));
    }

    fn physical_monitor(
        (width, height): (u32, u32),
        (x, y): (i32, i32),
        scale: f64,
        transform: u8,
    ) -> Value {
        serde_json::json!({
            "id": 0, "name": "eDP-1", "x": x, "y": y, "width": width, "height": height,
            "scale": scale, "transform": transform, "focused": true,
            "dpmsStatus": true, "disabled": false, "mirrorOf": "none",
            "hardwareDetails": {"backend": "drm"},
        })
    }

    #[test]
    fn extend_places_native_pixels_below_logical_bottom_edge() {
        let laptop = physical_monitor((2944, 1840), (2455, 3338), 1.6, 0);
        let layout = ExtendLayout::choose(&[laptop], (2360, 1640)).unwrap();
        assert_eq!(
            layout.bounds,
            Rect::from_origin(2455, 4488, 1180, 820).unwrap()
        );
        assert_eq!(
            layout.rule("Duet-fixture"),
            r#"hl.monitor({ output = "Duet-fixture", mode = "2360x1640@60", position = "2455x4488", scale = 2, transform = 0 })"#
        );
        let mut observed = physical_monitor((2360, 1640), (2455, 4488), 2.0, 0);
        observed["hardwareDetails"]["backend"] = "headless".into();
        assert!(layout.matches(&observed));
        observed["width"] = 1920.into();
        assert!(!layout.matches(&observed));
    }

    #[test]
    fn extend_uses_rotated_extent_and_fractional_rounding_at_negative_origins() {
        for transform in [1, 3, 5, 7] {
            let anchor = physical_monitor((3840, 2160), (-2200, -80), 1.4, transform);
            let layout = ExtendLayout::choose(&[anchor], (2360, 1640)).unwrap();
            assert_eq!(layout.bounds.left, -2200);
            assert_eq!(layout.bounds.top, 2663);
        }
        let anchor = physical_monitor((3840, 2160), (-2200, -80), 1.4, 2);
        assert_eq!(
            ExtendLayout::choose(&[anchor], (2360, 1640))
                .unwrap()
                .bounds
                .top,
            1463
        );
    }

    #[test]
    fn extend_chooses_an_unoccupied_edge_without_modifying_any_anchor() {
        let mut focused = physical_monitor((1600, 900), (0, 0), 1.0, 0);
        let mut right = physical_monitor((1920, 1080), (1600, 0), 1.0, 0);
        right["id"] = 1.into();
        right["name"] = "DP-1".into();
        right["focused"] = false.into();
        let layout = ExtendLayout::choose(&[right.clone(), focused.clone()], (2360, 1640)).unwrap();
        assert_eq!(layout.bounds, Rect::from_origin(0, 900, 1180, 820).unwrap());
        let mut below = physical_monitor((1600, 900), (0, 900), 1.0, 0);
        below["id"] = 1.into();
        below["name"] = "DP-1".into();
        below["focused"] = false.into();
        let fallback = ExtendLayout::choose(&[focused.clone(), below], (2360, 1640)).unwrap();
        assert_eq!(
            fallback.bounds,
            Rect::from_origin(1600, 0, 1180, 820).unwrap()
        );
        focused["dpmsStatus"] = false.into();
        right["hardwareDetails"]["backend"] = "headless".into();
        assert!(ExtendLayout::choose(&[focused, right], (2360, 1640)).is_none());
    }

    #[test]
    fn selects_only_the_named_physical_connector() {
        assert!(physical_connector("card12-DP-7", "DP-7"));
        assert!(!physical_connector("card12-DP-7", "DP-8"));
        assert!(!physical_connector("card-Virtual-1", "Virtual-1"));
        assert!(!physical_connector("card0-Writeback-1", "Writeback-1"));
        assert!(!physical_connector("notcard-DP-7", "DP-7"));
    }

    #[test]
    fn encoder_uses_scoped_input_and_even_aspect_preserving_limits() {
        assert_eq!(video_size((2360, 1640)), (2360, 1640));
        assert_eq!(video_size((1640, 2360)), (1640, 2360));
        assert_eq!(video_size((1920, 1080)), (1920, 1080));
        assert_eq!(video_size((3840, 2160)), (2560, 1440));
        assert_eq!(video_size((2361, 1641)), (2360, 1640));
        let pipeline = encoder_args("target-object=77", 2360, 1640);
        assert_eq!(
            &pipeline[..5],
            &[
                "-q",
                "pipewiresrc",
                "fd=0",
                "target-object=77",
                "keepalive-time=250"
            ]
        );
        assert!(pipeline.iter().any(|arg| arg == "video/x-raw,format=I420,width=2360,height=1640,framerate=15/1,pixel-aspect-ratio=1/1"));
        assert!(pipeline.iter().any(|arg| arg == "add-borders=true"));
        assert!(pipeline.iter().any(|arg| arg == "bitrate=8000"));
        assert!(pipeline.iter().any(|arg| arg == "aud=true"));
        assert_eq!(
            &pipeline[pipeline.len() - 3..],
            &["fdsink", "fd=1", "sync=false"]
        );
    }

    #[test]
    fn extend_does_not_stream_another_output() {
        assert!(verify_owned_output("Duet-owned", Some("Duet-owned")).is_ok());
        assert!(verify_owned_output("Duet-owned", Some("DP-1")).is_err());
        assert!(verify_owned_output("Duet-owned", None).is_err());
    }
}
