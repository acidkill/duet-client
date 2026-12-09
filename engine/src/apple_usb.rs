use std::env;
use std::ffi::{c_char, c_int, c_uint};
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::ptr;
use std::slice;

use anyhow::{Context, Result, ensure};

#[derive(Debug)]
pub(crate) struct DuetPortRefused;

impl std::fmt::Display for DuetPortRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "opening wired Duet port {DUET_DIRECT_PORT}")
    }
}

#[derive(Debug)]
pub(crate) enum IpadUsbUnavailable {
    Enumeration,
    NoWiredDevice,
}

impl std::fmt::Display for IpadUsbUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Enumeration => "enumerating devices via usbmuxd",
            Self::NoWiredDevice => "no wired Apple device found",
        })
    }
}

const DUET_DIRECT_PORT: u16 = 3838;
const CONNECTION_TYPE_USB: c_uint = 1;

// Public usbmuxd_device_info_t from usbmuxd.h.
#[repr(C)]
struct DeviceInfo {
    handle: u32,
    _product_id: u32,
    _udid: [c_char; 44],
    conn_type: c_uint,
    _conn_data: [u8; 200],
}

#[link(name = "usbmuxd-2.0")]
unsafe extern "C" {
    fn usbmuxd_get_device_list(devices: *mut *mut DeviceInfo) -> c_int;
    fn usbmuxd_device_list_free(devices: *mut *mut DeviceInfo) -> c_int;
    fn usbmuxd_connect(handle: u32, tcp_port: u16) -> c_int;
}

struct DeviceList(*mut DeviceInfo);

impl Drop for DeviceList {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: This is the original list returned by libusbmuxd, freed exactly once.
            unsafe { usbmuxd_device_list_free(&mut self.0) };
        }
    }
}

fn wired_device() -> Result<u32> {
    let mut list = DeviceList(ptr::null_mut());
    // SAFETY: libusbmuxd writes the owned list pointer to valid, initialized storage.
    let count = check_result(unsafe { usbmuxd_get_device_list(&mut list.0) })
        .context(IpadUsbUnavailable::Enumeration)?;
    let devices = if count == 0 {
        &[]
    } else {
        ensure!(!list.0.is_null(), "usbmuxd returned no device list");
        // SAFETY: A positive count guarantees this many initialized records in the owned list.
        unsafe { slice::from_raw_parts(list.0, count as usize) }
    };
    select_wired_device(devices)
}

fn select_wired_device(devices: &[DeviceInfo]) -> Result<u32> {
    let mut wired = devices
        .iter()
        .filter(|device| device.conn_type == CONNECTION_TYPE_USB);
    let device = wired.next().context(IpadUsbUnavailable::NoWiredDevice)?;
    ensure!(
        wired.next().is_none(),
        "more than one wired Apple device found"
    );
    Ok(device.handle)
}

pub fn connect() -> Result<OwnedFd> {
    if let Some(address) = env::var_os("USBMUXD_SOCKET_ADDRESS") {
        ensure!(
            address
                .as_bytes()
                .strip_prefix(b"UNIX:/")
                .is_some_and(|path| !path.is_empty()),
            "USBMUXD_SOCKET_ADDRESS must point to a local Unix socket"
        );
    }

    let handle = wired_device()?;
    // SAFETY: The handle came from a USB entry. The library takes the port in host byte order.
    let fd = duet_port_result(unsafe { usbmuxd_connect(handle, DUET_DIRECT_PORT) })?;
    // SAFETY: A nonnegative result is a newly owned, open local Unix socket descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

pub(crate) fn duet_port_result(result: c_int) -> Result<c_int> {
    check_result(result).map_err(|err| {
        if err.kind() == io::ErrorKind::ConnectionRefused {
            anyhow::Error::new(err).context(DuetPortRefused)
        } else {
            anyhow::Error::new(err).context(format!("opening wired Duet port {DUET_DIRECT_PORT}"))
        }
    })
}

pub fn probe() -> Result<()> {
    drop(connect()?);
    println!(
        "Apple USB mux opened and closed port {DUET_DIRECT_PORT}. No application bytes sent. No Duet display session was started."
    );
    Ok(())
}

fn check_result(result: c_int) -> io::Result<c_int> {
    if result < 0 {
        Err(io::Error::from_raw_os_error(-result))
    } else {
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wired_selection_distinguishes_missing_and_multiple_devices() {
        let device = |handle, conn_type| DeviceInfo {
            handle,
            _product_id: 0,
            _udid: [0; 44],
            conn_type,
            _conn_data: [0; 200],
        };
        for devices in [&[][..], &[device(1, 2)][..]] {
            assert!(
                select_wired_device(devices)
                    .unwrap_err()
                    .is::<IpadUsbUnavailable>()
            );
        }
        assert_eq!(
            select_wired_device(&[device(1, 2), device(2, CONNECTION_TYPE_USB)]).unwrap(),
            2
        );
        let multiple = select_wired_device(&[
            device(1, CONNECTION_TYPE_USB),
            device(2, CONNECTION_TYPE_USB),
        ]);
        assert_eq!(
            multiple.unwrap_err().to_string(),
            "more than one wired Apple device found"
        );
    }
}
