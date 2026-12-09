#!/usr/bin/env python3
"""Optional count-only gst-launch wrapper for diagnosing Duet's first frame.

Place a symlink named gst-launch-1.0 in a private directory on the test
engine's PATH. The wrapper reports one summary to stderr when the encoder
exits. It leaves the scoped input descriptor and binary stdout as supplied.
Only the Duet AVC pipeline and its offline fixture are traced.
"""

import os
import shutil
import sys

TAPS = {
    "videoconvert": "duet_capture_raw",
    "x264enc": "duet_capture_rate",
    "fdsink": "duet_capture_avc",
}


def summarize(fd):
    counts = {name.encode() + b":sink>": 0 for name in TAPS.values()}
    available = False
    with os.fdopen(fd, "rb") as trace:
        while line := trace.readline(2048):
            fields = line.split(maxsplit=8)
            if len(fields) >= 5 and fields[4] == b"GST_STATES":
                available = True
            if (
                len(fields) >= 8
                and fields[4] == b"GST_SCHEDULING"
                and fields[6:8] == [b"calling", b"chainfunction"]
            ):
                pad = fields[5].partition(b"<")[-1]
                if pad in counts:
                    counts[pad] += 1
            while len(line) == 2048 and not line.endswith(b"\n"):
                line = trace.readline(2048)

    raw, rate, avc = counts.values()
    os.write(
        2,
        (
            f"Duet capture trace available={str(available).lower()} "
            f"raw_buffers={raw} rate_buffers={rate} avc_units={avc}\n"
        ).encode(),
    )


def main():
    gst = shutil.which("gst-launch-1.0", path=os.defpath)
    if gst is None:
        sys.exit("gst-launch-1.0 is missing from the system path")

    args = sys.argv[1:]
    if (
        args[:3] not in (["-q", "pipewiresrc", "fd=0"], ["-q", "fdsrc", "fd=0"])
        or any(args.count(element) != 1 for element in TAPS)
    ):
        os.execv(gst, [gst, *args])
    for element, name in TAPS.items():
        args.insert(args.index(element) + 1, f"name={name}")

    read_fd, write_fd = os.pipe()
    os.set_inheritable(write_fd, True)
    if os.fork() == 0:
        os.close(write_fd)
        os.close(0)
        os.close(1)
        try:
            summarize(read_fd)
        finally:
            os._exit(0)

    os.close(read_fd)
    env = dict(os.environ)
    env.pop("GST_DEBUG_DUMP_DOT_DIR", None)
    env.pop("GST_TRACERS", None)
    env.update(
        GST_DEBUG="0,GST_STATES:4,GST_SCHEDULING:6",
        GST_DEBUG_COLOR_MODE="off",
        GST_DEBUG_NO_COLOR="1",
        GST_DEBUG_FILE=f"/proc/self/fd/{write_fd}",
    )
    # Preserve the PID that the engine owns and reaps. The reader sees EOF
    # when the encoder exits, including when the engine terminates it.
    os.execve(gst, [gst, *args], env)


if __name__ == "__main__":
    main()
