"""Exercise both Winc tile transports against the release executable."""

import base64
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

SAMPLE = Path(__file__).parent / "data" / "alpha.avif"
PIXELS = bytes([0, 0, 0, 255, 255, 255, 255, 64])


def send(method, params, request_id=None):
    message = {"jsonrpc": "2.0", "method": "winc/" + method, "params": params}
    if request_id is not None:
        message["id"] = request_id
    body = json.dumps(message).encode()
    process.stdin.write(f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
    process.stdin.flush()


def receive():
    header = process.stdout.readline()
    assert header.startswith(b"Content-Length: "), header
    assert process.stdout.readline() == b"\r\n"
    return json.loads(process.stdout.read(int(header.split(b":")[1])))


def check(directory):
    formats = ["rgbaFile", "rgbaBase64"]
    caps = {"documentView": {"version": 1, "formats": formats, "placements": ["tab"]}}
    send("initialize", {"protocol": 1, "locale": "en-US", "capabilities": caps})
    tab = {"page": "preview", "tab": 42}
    source = {"path": str(SAMPLE.resolve()), "remote": None}
    send("pageOpened", tab | source)
    render = receive()
    assert render["method"] == "winc/render"
    node, = render["params"]["nodes"]
    assert node["type"] == "documentView" and node["formats"] == formats

    snapshot = directory / "input"
    snapshot.write_bytes(SAMPLE.read_bytes())
    view = {"view": 9, "snapshot": 23}
    content = {"token": 61, "path": str(snapshot), "remote": None, "bytes": snapshot.stat().st_size}
    file_input = source | {"kind": "file", "content": content}
    send("viewLayout", tab | view | {"id": node["id"], "input": file_input}, 1)
    layout = receive()["result"]
    assert layout["readOnly"] and layout["pages"] == [{"width": 2, "height": 1}]
    assert "2 × 1" in receive()["params"]["title"]
    snapshot.unlink()

    tile = view | {"index": 0, "size": [2, 1], "rect": [0, 0, 2, 1], "scale": 1, "devicePixelRatio": 1}
    send("viewTile", tile | {"format": "rgbaBase64"}, 2)
    assert base64.b64decode(receive()["result"]["data"]) == PIXELS
    output = directory / "tile"
    output.touch()
    target = {"token": 78, "path": str(output), "remote": None}
    send("viewTile", tile | {"format": "rgbaFile", "target": target}, 3)
    assert receive()["result"] == {"token": 78, "bytes": len(PIXELS)}
    assert output.read_bytes() == PIXELS

    send("releaseView", view)
    send("viewTile", tile | {"format": "rgbaBase64"}, 4)
    assert receive()["error"]["code"] == -32002
    send("pageClosed", tab)
    send("exit", {})


if __name__ == "__main__":
    with TemporaryDirectory() as folder:
        with subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
            try:
                check(Path(folder).resolve())
                assert process.wait(timeout=5) == 0
            finally:
                if process.poll() is None:
                    process.kill()
