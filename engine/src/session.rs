use std::collections::HashMap;
use std::io::{self, Write};

use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use zbus::connection::Builder;
use zbus::fdo::{self, Properties};
use zbus::message::{Sequence, Type};
use zbus::object_server::{Interface, SignalEmitter};
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant, interface};

use crate::{Mode, Shutdown, preview};

const NAME: &str = "io.github.acidkill.DuetLinux1";
const PATH: &str = "/io/github/acidkill/DuetLinux1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
type PropertiesMap = HashMap<String, OwnedVariant>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Connecting,
    Active(Mode),
    Error,
    DuetPortRefused,
    IpadUsbUnavailable,
}

impl Phase {
    fn state(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Connecting => "connecting",
            Self::Active(Mode::Clone) => "clone",
            Self::Active(Mode::Extend) => "extend",
            Self::Error | Self::DuetPortRefused | Self::IpadUsbUnavailable => "error",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Error => "session-failed",
            Self::DuetPortRefused => "duet-port-refused",
            Self::IpadUsbUnavailable => "ipad-usb-unavailable",
            _ => "none",
        }
    }
}

type Reply = oneshot::Sender<fdo::Result<()>>;

enum Action {
    Start(Mode, Reply),
    Stop(Reply),
}

struct Session {
    actions: mpsc::Sender<Action>,
    phase: watch::Receiver<Phase>,
}

#[interface(name = "io.github.acidkill.DuetLinux1")]
impl Session {
    async fn start(&self, mode: &str) -> fdo::Result<()> {
        let mode = Mode::parse(mode)
            .ok_or_else(|| fdo::Error::InvalidArgs("expected clone or extend".into()))?;
        self.request(|reply| Action::Start(mode, reply)).await
    }

    async fn stop(&self) -> fdo::Result<()> {
        self.request(Action::Stop).await
    }

    #[zbus(property)]
    fn state(&self) -> &'static str {
        self.phase.borrow().state()
    }

    #[zbus(property)]
    fn detail(&self) -> &'static str {
        self.phase.borrow().detail()
    }
}

impl Session {
    async fn request(&self, action: impl FnOnce(Reply) -> Action) -> fdo::Result<()> {
        let (reply, result) = oneshot::channel();
        self.actions
            .try_send(action(reply))
            .map_err(|_| fdo::Error::Failed("session engine is busy or unavailable".into()))?;
        result
            .await
            .map_err(|_| fdo::Error::Failed("session engine unavailable".into()))?
    }
}

struct Worker {
    mode: Mode,
    cancel: oneshot::Sender<()>,
    ready: oneshot::Receiver<()>,
    ready_read: bool,
    task: JoinHandle<Result<()>>,
}

impl Worker {
    fn start(mode: Mode) -> Self {
        let (cancel, stop) = oneshot::channel();
        let (first_frame, ready) = oneshot::channel();
        let task = tokio::spawn(preview::stream(mode, stop, first_frame));
        Self {
            mode,
            cancel,
            ready,
            ready_read: false,
            task,
        }
    }

    async fn stop(self) -> Result<()> {
        let _ = self.cancel.send(());
        self.task.await.context("joining the capture session")?
    }
}

enum Event {
    FirstFrame(bool),
    Finished(Result<()>),
}

async fn worker_event(worker: Option<&mut Worker>) -> Event {
    let Some(worker) = worker else {
        return std::future::pending().await;
    };
    tokio::select! {
        biased;
        result = &mut worker.task => Event::Finished(result.context("joining the capture session").and_then(|result| result)),
        result = &mut worker.ready, if !worker.ready_read => Event::FirstFrame(result.is_ok()),
    }
}

async fn set_phase(
    phase: &watch::Sender<Phase>,
    next: Phase,
    emitter: &SignalEmitter<'_>,
) -> zbus::Result<()> {
    if *phase.borrow() != next {
        phase.send_replace(next);
        Properties::properties_changed(
            emitter,
            Session::name(),
            HashMap::from([
                ("State", Variant::from(next.state())),
                ("Detail", Variant::from(next.detail())),
            ]),
            Default::default(),
        )
        .await?;
    }
    Ok(())
}

fn final_phase(result: &Result<()>) -> Phase {
    match result {
        Ok(()) => Phase::Idle,
        Err(err) => {
            eprintln!("duet-engine: {err:#}");
            if err.is::<crate::apple_usb::DuetPortRefused>() {
                Phase::DuetPortRefused
            } else if err.is::<crate::apple_usb::IpadUsbUnavailable>() {
                Phase::IpadUsbUnavailable
            } else {
                Phase::Error
            }
        }
    }
}

async fn run_session(
    mut actions: mpsc::Receiver<Action>,
    phase: watch::Sender<Phase>,
    emitter: SignalEmitter<'_>,
    mut shutdown: oneshot::Receiver<()>,
) -> Result<()> {
    let mut worker = None;
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            action = actions.recv() => match action {
                Some(Action::Start(mode, reply)) => {
                    if worker.is_some() {
                        let _ = reply.send(Err(fdo::Error::Failed("a session already exists".into())));
                    } else if !reply.is_closed() {
                        set_phase(&phase, Phase::Connecting, &emitter).await?;
                        worker = Some(Worker::start(mode));
                        let _ = reply.send(Ok(()));
                    }
                }
                Some(Action::Stop(reply)) => {
                    let result = match worker.take() {
                        Some(worker) => worker.stop().await,
                        None => Ok(()),
                    };
                    set_phase(&phase, final_phase(&result), &emitter).await?;
                    let _ = reply.send(result.map_err(|_| fdo::Error::Failed("could not stop the capture session".into())));
                }
                None => break,
            },
            event = worker_event(worker.as_mut()) => match event {
                Event::FirstFrame(got_frame) => {
                    let current = worker.as_mut().expect("worker event without worker");
                    current.ready_read = true;
                    if got_frame {
                        set_phase(&phase, Phase::Active(current.mode), &emitter).await?;
                    }
                }
                Event::Finished(result) => {
                    worker.take();
                    set_phase(&phase, final_phase(&result), &emitter).await?;
                }
            },
        }
    }
    match worker {
        Some(worker) => worker.stop().await,
        None => Ok(()),
    }
}

pub async fn serve() -> Result<()> {
    let mut shutdown = Shutdown::new()?;
    let (actions_tx, actions) = mpsc::channel(4);
    let (phase, status) = watch::channel(Phase::Idle);
    let conn = Builder::session()
        .name(NAME)
        .allow_name_replacements(false)
        .replace_existing_names(false)
        .serve_at(
            PATH,
            Session {
                actions: actions_tx,
                phase: status,
            },
        )
        .build()
        .await
        .context("owning the Duet Linux session bus name")?;
    let emitter = SignalEmitter::new(&conn, PATH)?;
    let (end, stopped) = oneshot::channel();
    let mut service = std::pin::pin!(run_session(actions, phase, emitter, stopped));
    let mut messages = MessageStream::from(&conn);
    let result = tokio::select! {
        biased;
        _ = shutdown.wait() => Ok(()),
        result = &mut service => return result,
        result = async {
            while let Some(message) = messages.next().await {
                message?;
            }
            bail!("session bus disconnected")
        } => result,
    };
    let _ = end.send(());
    result.and(service.await)
}

pub async fn start(mode: &str) -> Result<()> {
    let conn = Connection::session().await?;
    conn.call_method(Some(NAME), PATH, Some(NAME), "Start", &(mode,))
        .await?;
    Ok(())
}

pub async fn stop() -> Result<()> {
    let conn = Connection::session().await?;
    if let (Some(owner), _) = find_owner(&conn).await? {
        match conn
            .call_method(Some(owner.as_str()), PATH, Some(NAME), "Stop", &())
            .await
        {
            Err(err) if owner_gone(&err) => {}
            result => {
                result?;
            }
        }
    }
    Ok(())
}

async fn find_owner(conn: &Connection) -> Result<(Option<String>, Sequence)> {
    match conn
        .call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "GetNameOwner", &(NAME,))
        .await
    {
        Ok(reply) => Ok((Some(reply.body().deserialize()?), reply.recv_position())),
        Err(err) if owner_gone(&err) => Ok((None, Sequence::default())),
        Err(err) => Err(err.into()),
    }
}

fn owner_gone(err: &zbus::Error) -> bool {
    matches!(err, zbus::Error::FDO(err) if matches!(
        **err,
        fdo::Error::NameHasNoOwner(_) | fdo::Error::ServiceUnknown(_) | fdo::Error::NoReply(_)
    ))
}

async fn snapshot(conn: &Connection, owner: Option<&str>) -> Result<(PropertiesMap, Sequence)> {
    if let Some(owner) = owner {
        match conn
            .call_method(Some(owner), PATH, Some(PROPERTIES), "GetAll", &(NAME,))
            .await
        {
            Ok(reply) => return Ok((reply.body().deserialize()?, reply.recv_position())),
            Err(err) if owner_gone(&err) => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok((PropertiesMap::new(), Sequence::default()))
}

fn property<'a>(properties: &'a PropertiesMap, name: &str) -> Result<Option<&'a str>> {
    properties
        .get(name)
        .map(|value| <&str>::try_from(&**value))
        .transpose()
        .map_err(Into::into)
}

pub async fn status() -> Result<()> {
    let conn = Connection::session().await?;
    let (owner, _) = find_owner(&conn).await?;
    let (properties, _) = snapshot(&conn, owner.as_deref()).await?;
    println!(
        "{} {}",
        property(&properties, "State")?.unwrap_or("idle"),
        property(&properties, "Detail")?.unwrap_or("engine-unavailable")
    );
    Ok(())
}

pub async fn watch(details: bool) -> Result<()> {
    let conn = Connection::session().await?;
    // Both signals start with NAME. A single match stream preserves their bus order.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .arg(0, NAME)
        .build()?;
    let mut changes = MessageStream::for_match_rule(rule, &conn, None).await?;
    let (mut owner, owner_position) = find_owner(&conn).await?;
    let (properties, mut snapshot_position) = snapshot(&conn, owner.as_deref()).await?;

    let mut last = String::new();
    publish_snapshot(&conn, &mut last, &properties, details).await?;

    while let Some(message) = changes.next().await {
        let message = message?;
        let header = message.header();
        let iface = header.interface().map(|value| value.as_str());
        let sender = header.sender().map(|value| value.as_str());
        let member = header.member().map(|value| value.as_str());
        let path = header.path().map(|value| value.as_str());

        if (sender, iface, member, path)
            == (
                Some(DBUS),
                Some(DBUS),
                Some("NameOwnerChanged"),
                Some(DBUS_PATH),
            )
            && message.recv_position() > owner_position
        {
            let (_, _, new): (String, String, String) = message.body().deserialize()?;
            owner = (!new.is_empty()).then_some(new);
            let (properties, position) = snapshot(&conn, owner.as_deref()).await?;
            snapshot_position = position;
            publish_snapshot(&conn, &mut last, &properties, details).await?;
        } else if owner.is_some()
            && sender == owner.as_deref()
            && (iface, member, path) == (Some(PROPERTIES), Some("PropertiesChanged"), Some(PATH))
            && message.recv_position() > snapshot_position
        {
            let (_, changes, _): (String, PropertiesMap, Vec<String>) =
                message.body().deserialize()?;
            if let Some(state) = property(&changes, "State")? {
                let detail = if details {
                    Some(property(&changes, "Detail")?.unwrap_or("none"))
                } else {
                    None
                };
                publish(&mut last, state, detail)?;
            }
        }
    }
    Ok(())
}

async fn publish_snapshot(
    conn: &Connection,
    last: &mut String,
    properties: &PropertiesMap,
    details: bool,
) -> Result<()> {
    let state = property(properties, "State")?.unwrap_or("idle");
    let detail = if details {
        Some(match property(properties, "Detail")? {
            Some(detail) => detail,
            None if properties.is_empty() && is_activatable(conn).await? => "engine-activatable",
            None => "engine-unavailable",
        })
    } else {
        None
    };
    publish(last, state, detail)
}

async fn is_activatable(conn: &Connection) -> Result<bool> {
    let reply = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        conn.call_method(
            Some(DBUS),
            DBUS_PATH,
            Some(DBUS),
            "ListActivatableNames",
            &(),
        ),
    )
    .await
    .context("checking for an activatable Duet engine")??;
    let names: Vec<String> = reply.body().deserialize()?;
    Ok(names.iter().any(|name| name == NAME))
}

fn publish(last: &mut String, state: &str, detail: Option<&str>) -> Result<()> {
    ensure!(
        matches!(state, "idle" | "connecting" | "clone" | "extend" | "error"),
        "invalid state from engine"
    );
    let line = match detail {
        Some(detail) => {
            ensure!(
                !detail.is_empty() && !detail.chars().any(char::is_whitespace),
                "invalid detail from engine"
            );
            format!("{state} {detail}")
        }
        None => state.to_owned(),
    };
    if *last != line {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{line}").context("writing watch state")?;
        stdout.flush()?;
        *last = line;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_wired_ipad_unavailable_from_usb_enumeration() {
        use crate::apple_usb::IpadUsbUnavailable;

        let enumeration = Err(io::Error::from(io::ErrorKind::ConnectionRefused))
            .context(IpadUsbUnavailable::Enumeration);
        let no_wired_device = None.context(IpadUsbUnavailable::NoWiredDevice);
        for result in [enumeration, no_wired_device] {
            let phase = final_phase(&result.context("opening wired session"));
            assert_eq!(phase.state(), "error");
            assert_eq!(phase.detail(), "ipad-usb-unavailable");
        }
    }

    #[test]
    fn only_refused_duet_port_gets_guidance() {
        let refused = crate::apple_usb::duet_port_result(-111).context("starting session");
        assert_eq!(
            final_phase(&refused.map(|_| ())).detail(),
            "duet-port-refused"
        );
        let other_port = Err(anyhow::Error::new(io::Error::from(
            io::ErrorKind::ConnectionRefused,
        )));
        assert_eq!(final_phase(&other_port).detail(), "session-failed");
        let other_error = crate::apple_usb::duet_port_result(-5);
        assert_eq!(
            final_phase(&other_error.map(|_| ())).detail(),
            "session-failed"
        );
        assert_eq!(final_phase(&Ok(())).detail(), "none");
    }
}
