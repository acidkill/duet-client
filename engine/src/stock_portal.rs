use std::env;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use ashpd::desktop::screencast::{Screencast, SourceType};
use openssl::rand::rand_bytes;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};
use zbus::{Connection, connection::Builder};

use crate::Shutdown;

const BUS: &str = "/usr/bin/dbus-daemon";
const FRONTEND: &str = "/usr/lib/xdg-desktop-portal";
const BACKEND: &str = "/usr/lib/xdg-desktop-portal-hyprland";
const BACKEND_OVERRIDE: &str = "DUET_XDPH_BACKEND";
const PICKER: &str = "/usr/bin/hyprland-share-picker";
const GSETTINGS_SCHEMAS: &str = "/usr/share/glib-2.0/schemas";
const FRONTEND_NAME: &str = "org.freedesktop.portal.Desktop";
const BACKEND_NAME: &str = "org.freedesktop.impl.portal.desktop.hyprland";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const DBUS_NAME: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(8);
const RETRY: Duration = Duration::from_millis(50);

const PREFERRED: &str =
    "[preferred]\ndefault=none\norg.freedesktop.impl.portal.ScreenCast=hyprland\n";
const DESCRIPTOR: &str = "[portal]\nDBusName=org.freedesktop.impl.portal.desktop.hyprland\nInterfaces=org.freedesktop.impl.portal.ScreenCast;\n";

pub struct StockPortal {
    root: PathBuf,
    wayland: PathBuf,
    pipewire: PathBuf,
    backend: PathBuf,
    children: Vec<Child>,
}

impl StockPortal {
    pub fn for_extend() -> Result<Option<Self>> {
        let Some(_signature) = env::var_os("HYPRLAND_INSTANCE_SIGNATURE").filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        if ![BUS, FRONTEND, PICKER].into_iter().all(executable)
            || !Path::new(GSETTINGS_SCHEMAS)
                .join("gschemas.compiled")
                .is_file()
        {
            return Ok(None);
        }
        let Some(runtime) = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        else {
            return Ok(None);
        };
        let Some(display) = env::var_os("WAYLAND_DISPLAY").filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let wayland = runtime.join(display);
        let pipewire = env::var_os("PIPEWIRE_RUNTIME_DIR").map_or(runtime, PathBuf::from);
        if env::var_os("PIPEWIRE_REMOTE").is_some_and(|remote| remote != "pipewire-0")
            || !pipewire.is_absolute()
            || !socket(&wayland)
            || !socket(&pipewire.join("pipewire-0"))
        {
            return Ok(None);
        }
        let backend_override = env::var_os(BACKEND_OVERRIDE);
        let backend = backend_program(backend_override.as_deref())?;
        if backend_override.is_none() && !executable(&backend) {
            return Ok(None);
        }
        Ok(Some(Self::new(wayland, pipewire, backend)?))
    }

    fn new(wayland: PathBuf, pipewire: PathBuf, backend: PathBuf) -> Result<Self> {
        let mut random = [0; 8];
        rand_bytes(&mut random).context("generating a private portal directory name")?;
        let root =
            Path::new("/tmp").join(format!("duet-stock-{:016x}", u64::from_ne_bytes(random)));
        DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .context("creating the private portal directory")?;
        let portal = Self {
            root,
            wayland,
            pipewire,
            backend,
            children: Vec::new(),
        };
        portal.write_config()?;
        Ok(portal)
    }

    fn address(&self) -> String {
        format!("unix:path={}/bus", self.root.display())
    }

    fn write_config(&self) -> Result<()> {
        for directory in ["config/hypr", "data", "cache", "state", "portals"] {
            fs::create_dir_all(self.root.join(directory))?;
        }
        // This bus has no service activation directories or references to the user's bus.
        fs::write(
            self.root.join("bus.conf"),
            format!(
                r#"<busconfig>
  <type>session</type><listen>{}</listen><auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/>
  </policy>
</busconfig>
"#,
                self.address(),
            ),
        )?;
        fs::write(self.root.join("portals/portals.conf"), PREFERRED)?;
        fs::write(self.root.join("portals/hyprland.portal"), DESCRIPTOR)?;
        fs::write(
            self.root.join("config/hypr/xdph.conf"),
            format!(
                "screencopy {{\n    custom_picker_binary = {PICKER}\n    allow_token_by_default = 0\n}}\n"
            ),
        )?;
        Ok(())
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.root)
            .env(
                "LANG",
                env::var_os("LANG").unwrap_or_else(|| "C.UTF-8".into()),
            )
            .env("XDG_RUNTIME_DIR", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_CONFIG_DIRS", self.root.join("config"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_DATA_DIRS", self.root.join("data"))
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_CURRENT_DESKTOP", "Hyprland")
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_DESKTOP_PORTAL_DIR", self.root.join("portals"))
            .env("GSETTINGS_SCHEMA_DIR", GSETTINGS_SCHEMAS)
            .env("GSETTINGS_BACKEND", "memory")
            .env("WAYLAND_DISPLAY", &self.wayland)
            .env("PIPEWIRE_RUNTIME_DIR", &self.pipewire)
            .env("QT_QPA_PLATFORM", "wayland")
            .env("DBUS_SESSION_BUS_ADDRESS", self.address())
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}/no-system-bus", self.root.display()),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        command
    }

    fn launch(&mut self, mut command: Command) -> Result<u32> {
        self.children.push(
            command
                .spawn()
                .context("starting an owned private portal process")?,
        );
        self.children
            .last()
            .and_then(Child::id)
            .context("reading an owned portal process ID")
    }

    async fn start_bus(&mut self) -> Result<Connection> {
        let mut bus = self.command(BUS);
        bus.arg("--nofork")
            .arg("--config-file")
            .arg(self.root.join("bus.conf"));
        self.launch(bus)
            .context("starting the private ScreenCast message bus")?;
        let address = self.address();
        loop {
            if let Ok(connection) = Builder::address(address.as_str()).build().await {
                return Ok(connection);
            }
            sleep(RETRY).await;
        }
    }

    pub async fn start(&mut self) -> Result<Screencast> {
        timeout(STARTUP_TIMEOUT, async {
            let connection = self.start_bus().await?;
            let backend = self
                .launch(self.command(&self.backend))
                .context("starting the stock Hyprland portal")?;
            wait_for_owner(&connection, BACKEND_NAME, backend).await?;
            // The backend claims its name before registering all its Wayland interfaces.
            loop {
                if connection
                    .call_method(
                        Some(BACKEND_NAME),
                        PORTAL_PATH,
                        Some("org.freedesktop.DBus.Properties"),
                        "Get",
                        &("org.freedesktop.impl.portal.ScreenCast", "version"),
                    )
                    .await
                    .is_ok()
                {
                    break;
                }
                sleep(RETRY).await;
            }
            self.start_frontend(connection).await
        })
        .await
        .context("waiting for the isolated stock ScreenCast portal")?
    }

    async fn start_frontend(&mut self, connection: Connection) -> Result<Screencast> {
        let mut command = self.command(FRONTEND);
        if cfg!(test) {
            command.stderr(Stdio::inherit());
        }
        let frontend = self
            .launch(command)
            .context("starting the private desktop portal")?;
        wait_for_owner(&connection, FRONTEND_NAME, frontend).await?;
        let portal = Screencast::with_connection(connection)
            .await
            .context("opening ScreenCast on the private message bus")?;
        ensure!(
            portal
                .available_source_types()
                .await?
                .contains(SourceType::MONITOR),
            "the private ScreenCast portal does not support monitors"
        );
        Ok(portal)
    }

    fn kill_groups(&self) {
        // XDPH runs the stock picker synchronously in its own inherited process group.
        for child in self.children.iter().rev() {
            if let Some(pid) = child
                .id()
                .and_then(|id| i32::try_from(id).ok())
                .filter(|id| *id > 1)
                .and_then(Pid::from_raw)
            {
                let _ = kill_process_group(pid, Signal::KILL);
            }
        }
    }

    pub async fn close(mut self) -> Result<()> {
        self.kill_groups();
        let reaped = timeout(Duration::from_secs(2), async {
            for child in self.children.iter_mut().rev() {
                child.wait().await?;
            }
            Ok::<_, std::io::Error>(())
        })
        .await
        .context("waiting for the private portal processes to stop");
        let removed = fs::remove_dir_all(&self.root).context("removing private portal files");
        reaped
            .and_then(|result| result.context("reaping private portal processes"))
            .and(removed)
    }
}

impl Drop for StockPortal {
    fn drop(&mut self) {
        self.kill_groups();
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn wait_for_owner(connection: &Connection, name: &str, expected: u32) -> Result<()> {
    loop {
        if let Ok(reply) = connection
            .call_method(
                Some(DBUS_NAME),
                DBUS_PATH,
                Some(DBUS_NAME),
                "GetConnectionUnixProcessID",
                &(name,),
            )
            .await
        {
            let pid: u32 = reply.body().deserialize()?;
            ensure!(
                pid == expected,
                "a private portal name is not owned by the launched process"
            );
            return Ok(());
        }
        sleep(RETRY).await;
    }
}

fn backend_program(override_path: Option<&OsStr>) -> Result<PathBuf> {
    let Some(override_path) = override_path else {
        return Ok(PathBuf::from(BACKEND));
    };
    let path = PathBuf::from(override_path);
    ensure!(
        path.is_absolute() && executable(&path),
        "{BACKEND_OVERRIDE} must be an absolute path to an executable file (got {path:?})"
    );
    Ok(path)
}

fn executable(path: impl AsRef<Path>) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn socket(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.file_type().is_socket())
}

// Checks startup and cleanup only. No CreateSession, SelectSources, or Start request is sent.
pub async fn probe() -> Result<()> {
    let mut shutdown = Shutdown::new()?;
    let mut portal =
        StockPortal::for_extend()?.context("stock ScreenCast prerequisites are unavailable")?;
    let result = tokio::select! {
        biased;
        _ = shutdown.wait() => Ok(false),
        result = portal.start() => result.map(|_| true),
    };
    let cleanup = portal.close().await;
    let ready = result?;
    cleanup?;
    if ready {
        println!(
            "Isolated stock ScreenCast portal ready and stopped. No screen capture requested."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_portal() -> StockPortal {
        let missing = PathBuf::from("/does-not-exist-duet-test");
        StockPortal::new(
            missing.join("wayland"),
            missing.join("pipewire"),
            backend_program(None).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn config_has_only_screencast_and_is_private() {
        let portal = fixture_portal();
        let root = portal.root.clone();
        assert_eq!(
            fs::metadata(&root).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let bus = fs::read_to_string(root.join("bus.conf")).unwrap();
        assert!(!bus.contains("servicedir") && !bus.contains("include"));
        assert_eq!(
            fs::read_to_string(root.join("portals/portals.conf")).unwrap(),
            PREFERRED
        );
        let picker = fs::read_to_string(root.join("config/hypr/xdph.conf")).unwrap();
        assert!(picker.contains(PICKER) && picker.contains("allow_token_by_default = 0"));
        let command = portal.command(&portal.backend);
        assert_eq!(command.as_std().get_program(), OsStr::new(BACKEND));
        let env = command
            .as_std()
            .get_envs()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(
            env[std::ffi::OsStr::new("XDG_RUNTIME_DIR")],
            Some(root.as_os_str())
        );
        assert_eq!(
            env[std::ffi::OsStr::new("DBUS_SESSION_BUS_ADDRESS")],
            Some(portal.address().as_ref())
        );
        assert_eq!(
            env[std::ffi::OsStr::new("PIPEWIRE_RUNTIME_DIR")],
            Some(portal.pipewire.as_os_str())
        );
        assert_eq!(
            env[std::ffi::OsStr::new("WAYLAND_DISPLAY")],
            Some(portal.wayland.as_os_str())
        );
        drop(portal);
        assert!(!root.exists());
    }

    #[test]
    fn explicit_backend_requires_an_absolute_executable_file() {
        let mut portal = fixture_portal();
        let backend = portal.root.join("fixture backend");
        for invalid in [
            Path::new("xdph"),
            Path::new(""),
            portal.root.as_path(),
            backend.as_path(),
        ] {
            let error = backend_program(Some(invalid.as_os_str())).unwrap_err();
            assert!(error.to_string().contains(BACKEND_OVERRIDE));
        }
        fs::write(&backend, "fixture").unwrap();
        fs::set_permissions(&backend, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(backend_program(Some(backend.as_os_str())).is_err());
        fs::set_permissions(&backend, fs::Permissions::from_mode(0o700)).unwrap();
        portal.backend = backend_program(Some(backend.as_os_str())).unwrap();
        assert_eq!(
            portal.command(&portal.backend).as_std().get_program(),
            backend.as_os_str()
        );
    }

    struct SyntheticScreenCast;

    #[zbus::interface(name = "org.freedesktop.impl.portal.ScreenCast")]
    impl SyntheticScreenCast {
        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            6
        }

        #[zbus(property)]
        fn available_source_types(&self) -> u32 {
            1
        }

        #[zbus(property)]
        fn available_cursor_modes(&self) -> u32 {
            3
        }
    }

    #[tokio::test]
    async fn packaged_frontend_exposes_screencast_without_activating_other_services() {
        let mut portal = fixture_portal();
        let root = portal.root.clone();
        let result = timeout(STARTUP_TIMEOUT, async {
            let bus = portal.start_bus().await?;
            let _fake = Builder::address(portal.address().as_str())
                .name(BACKEND_NAME)
                .serve_at(PORTAL_PATH, SyntheticScreenCast)
                .build()
                .await?;
            let _frontend = portal.start_frontend(bus.clone()).await?;

            let activatable = bus
                .call_method(
                    Some(DBUS_NAME),
                    DBUS_PATH,
                    Some(DBUS_NAME),
                    "ListActivatableNames",
                    &(),
                )
                .await?;
            let activatable: Vec<String> = activatable.body().deserialize()?;
            assert!(
                activatable.iter().all(|name| name == DBUS_NAME),
                "{activatable:?}"
            );
            let names = bus
                .call_method(
                    Some(DBUS_NAME),
                    DBUS_PATH,
                    Some(DBUS_NAME),
                    "ListNames",
                    &(),
                )
                .await?;
            let names: Vec<String> = names.body().deserialize()?;
            assert!(
                names
                    .iter()
                    .filter(|name| !name.starts_with(':'))
                    .all(|name| [DBUS_NAME, FRONTEND_NAME, BACKEND_NAME].contains(&name.as_str())),
                "{names:?}"
            );
            assert!(!root.join("doc").exists());
            Ok::<_, anyhow::Error>(())
        })
        .await;
        portal.close().await.unwrap();
        result.unwrap().unwrap();
        assert!(!root.exists());
    }

    #[tokio::test]
    async fn cancelled_readiness_reaps_the_private_children() {
        let mut portal = fixture_portal();
        let address = portal.address();
        let root = portal.root.clone();
        let bus = timeout(STARTUP_TIMEOUT, portal.start_bus())
            .await
            .unwrap()
            .unwrap();
        let mut waiting = portal.command("/usr/bin/sh");
        waiting
            .args(["-c", "sleep 30 & printf x; wait"])
            .stdout(Stdio::piped());
        let pid = portal.launch(waiting).unwrap();
        let mut stdout = portal.children.last_mut().unwrap().stdout.take().unwrap();
        let mut byte = [0];
        let mut ready = tokio::io::ReadBuf::new(&mut byte);
        timeout(
            Duration::from_secs(1),
            std::future::poll_fn(|cx| {
                tokio::io::AsyncRead::poll_read(std::pin::Pin::new(&mut stdout), cx, &mut ready)
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(ready.filled(), b"x");

        let readiness = timeout(RETRY, wait_for_owner(&bus, BACKEND_NAME, pid)).await;
        assert!(readiness.is_err());
        portal.close().await.unwrap();

        let mut eof = tokio::io::ReadBuf::new(&mut byte);
        timeout(
            Duration::from_secs(1),
            std::future::poll_fn(|cx| {
                tokio::io::AsyncRead::poll_read(std::pin::Pin::new(&mut stdout), cx, &mut eof)
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            eof.filled().is_empty(),
            "a child of the private process still holds stdout"
        );
        assert!(!root.exists());
        assert!(Builder::address(address.as_str()).build().await.is_err());
    }
}
