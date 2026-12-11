#!/usr/bin/env python3
"""Install the own launcher on webOS, keeping Luna stdin open until completion."""
import argparse
import json
import os
import selectors
import subprocess
import time


def install(ipk, app_id, timeout=60):
    process = subprocess.Popen(
        ["luna-send", "-i", "luna://com.webos.appInstallService/dev/install",
         json.dumps({"id": app_id, "ipkUrl": ipk, "subscribe": True})],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    selector = selectors.DefaultSelector()
    selector.register(process.stdout, selectors.EVENT_READ)
    selector.register(process.stderr, selectors.EVENT_READ)
    deadline = time.monotonic() + timeout
    pending = bytearray()
    received = 0
    try:
        while time.monotonic() < deadline:
            for key, _ in selector.select(min(0.5, max(0, deadline - time.monotonic()))):
                data = os.read(key.fd, 8192)
                if not data:
                    selector.unregister(key.fileobj)
                    continue
                received += len(data)
                if received > 256 * 1024:
                    raise RuntimeError("Installer output exceeded limit")
                if key.fileobj is process.stderr:
                    continue
                pending.extend(data)
                while b"\n" in pending:
                    line, _, pending = pending.partition(b"\n")
                    try:
                        reply = json.loads(line)
                    except (ValueError, UnicodeDecodeError):
                        continue
                    details = reply.get("details") or {}
                    if reply.get("returnValue") is False or details.get("errorCode"):
                        raise RuntimeError(reply.get("errorText") or details.get("reason") or str(reply))
                    if reply.get("statusValue") == 30 or reply.get("state") == "installed":
                        print(json.dumps({"installed": True, "id": app_id, "details": details}))
                        return
            if process.poll() is not None:
                raise RuntimeError("Installer stopped before confirming installation")
        raise TimeoutError("App installation did not complete within deadline")
    finally:
        selector.close()
        if process.poll() is None:
            process.terminate()
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
        for stream in (process.stdin, process.stdout, process.stderr):
            stream.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ipk")
    parser.add_argument("--id", default="org.webosbrew.lg-hue-sync")
    args = parser.parse_args()
    install(args.ipk, args.id)
