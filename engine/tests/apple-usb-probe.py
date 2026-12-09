"""Exercise the real libusbmuxd client against a synthetic local mux daemon."""

import os
import plistlib
import select
import socket
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

HEADER = struct.Struct("<4I")


def device(device_id, connection_type):
    properties = {
        "DeviceID": device_id,
        "ConnectionType": connection_type,
        "ProductID": 0x1234,
        "SerialNumber": f"synthetic-{device_id}",
    }
    if connection_type == "Network":
        properties["NetworkAddress"] = b"\x10\x02" + bytes(14)
    return {"DeviceID": device_id, "Properties": properties}


def request(reader):
    length, version, message, tag = HEADER.unpack(reader.read(HEADER.size))
    assert (version, message) == (1, 8), (version, message)
    assert HEADER.size < length <= 4096, length
    return tag, plistlib.loads(reader.read(length - HEADER.size))


def reply(peer, tag, message):
    payload = plistlib.dumps(message)
    peer.sendall(HEADER.pack(HEADER.size + len(payload), 1, 8, tag) + payload)


def probe(engine, devices, wired=None, result=0):
    with tempfile.TemporaryDirectory(prefix="duet-mux-", dir="/tmp") as directory:
        mux = f"{directory}/mux.sock"
        env = dict(
            os.environ,
            USBMUXD_SOCKET_ADDRESS=f"UNIX:{mux}",
            DBUS_SESSION_BUS_ADDRESS=f"unix:path={directory}/no-bus",
        )
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener:
            listener.settimeout(5)
            listener.bind(mux)
            listener.listen()
            with subprocess.Popen(
                [engine, "probe-usb"], env=env, stdout=subprocess.PIPE,
                stderr=subprocess.PIPE, text=True,
            ) as child:
                try:
                    peer, _ = listener.accept()
                    with peer, peer.makefile("rb") as reader:
                        peer.settimeout(5)
                        tag, message = request(reader)
                        assert message["MessageType"] == "ListDevices", message
                        reply(peer, tag, {"DeviceList": devices})

                    if wired is not None:
                        peer, _ = listener.accept()
                        with peer, peer.makefile("rb") as reader:
                            peer.settimeout(5)
                            tag, message = request(reader)
                            assert message["MessageType"] == "Connect", message
                            assert message["DeviceID"] == wired, message
                            assert socket.ntohs(message["PortNumber"]) == 3838, message
                            reply(peer, tag, {"MessageType": "Result", "Number": result})
                            assert reader.read(1) == b"", "unexpected application bytes"

                    stdout, stderr = child.communicate(timeout=5)
                    assert not select.select([listener], [], [], 0)[0], "unexpected mux request"
                    return child.returncode, stdout, stderr
                finally:
                    if child.poll() is None:
                        child.kill()


def main():
    engine = Path(sys.argv[1] if len(sys.argv) > 1 else "engine/target/debug/duet-engine").resolve()
    network = device(2, "Network")
    usb = device(7, "USB")

    code, stdout, stderr = probe(engine, [network, usb], wired=7)
    assert code == 0 and not stderr, (code, stdout, stderr)
    assert "opened and closed port 3838" in stdout, stdout
    assert "No application bytes sent." in stdout, stdout
    assert "No Duet display session was started." in stdout, stdout

    for devices, error in [
        ([], "no wired Apple device found"),
        ([network], "no wired Apple device found"),
        ([usb, device(8, "USB")], "more than one wired Apple device found"),
    ]:
        code, stdout, stderr = probe(engine, devices)
        assert code == 1 and not stdout and error in stderr, (code, stdout, stderr)

    code, stdout, stderr = probe(engine, [usb], wired=7, result=3)
    assert code == 1 and not stdout and "opening wired Duet port 3838" in stderr, (
        code, stdout, stderr,
    )

    print("PASS: exact port 3838, wired selection, no application bytes, EOF, and failure cases")


if __name__ == "__main__":
    main()
