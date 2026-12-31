"""Exercise Winc tile transports, large photos and cache limits against the executable."""

import base64
import json
from itertools import count
from pathlib import Path
import subprocess
import struct
import sys
from tempfile import TemporaryDirectory

SAMPLE = Path(__file__).parent / "data" / "alpha.avif"
PIXELS = bytes([0, 0, 0, 255, 255, 255, 255, 64])
TILE_TOKENS = count(100)


def send(method, params, request_id=None, *, flush=True):
    method = method if method.startswith("$/") else "winc/" + method
    message = {"jsonrpc": "2.0", "method": method, "params": params}
    if request_id is not None:
        message["id"] = request_id
    body = json.dumps(message).encode()
    process.stdin.write(f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
    if flush:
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


def initialize(limits=None):
    caps = {
        "documentView": {
            "version": 1,
            "formats": ["rgbaFile", "rgbaBase64"],
            "placements": ["tab"],
            "limits": limits or {},
        }
    }
    send("initialize", {"protocol": 1, "locale": "en-US", "capabilities": caps})


def mount_image(tab, path, dimensions, snapshot=1, revert=False, error_code=-32001):
    view = {"view": tab, "snapshot": snapshot}
    content = {"token": tab, "path": str(path), "remote": None, "bytes": path.stat().st_size}
    params = {"page": "preview", "tab": tab} | view
    if revert:
        params |= {"version": 1, "content": content}
        method = "revert"
    else:
        source = {"path": str(path), "remote": None}
        params |= {"id": "image", "input": source | {"kind": "file", "content": content}}
        method = "viewLayout"
    send(method, params, 1)
    reply = receive()
    if dimensions is None:
        assert reply["error"]["code"] == error_code, reply
    else:
        width, height = dimensions
        assert reply["result"]["pages"] == [{"width": width, "height": height}], reply
        title = receive()
        assert title["method"] == "winc/setTitle", title
        assert f"{width} × {height}" in title["params"]["title"], title
    return view


def open_image(tab, path, dimensions):
    source = {"path": str(path), "remote": None}
    send("pageOpened", {"page": "preview", "tab": tab} | source)
    assert receive()["params"]["nodes"][0]["type"] == "documentView"
    return mount_image(tab, path, dimensions)


def check_red_tiles(view, dimensions, directory):
    width, height = dimensions
    tile = view | {
        "index": 0, "size": [width, height],
        "rect": [width // 2, height // 2, 1, 1],
        "scale": 1, "devicePixelRatio": 1,
    }
    send("viewTile", tile | {"format": "rgbaBase64"}, 2)
    pixel = base64.b64decode(receive()["result"]["data"])
    assert len(pixel) == 4 and pixel[0] > pixel[1] + pixel[2] and pixel[3] == 255, pixel

    # A fitted thumbnail traverses the whole source, including HEIC grid boundaries.
    token = next(TILE_TOKENS)
    output = directory / f"photo-tile-{token}.rgba"
    output.touch()
    tile |= {"size": [32, 24], "rect": [0, 0, 32, 24], "scale": 32 / width}
    target = {"token": token, "path": str(output), "remote": None}
    send("viewTile", tile | {"format": "rgbaFile", "target": target}, 3)
    reply = receive()
    assert reply.get("result") == {"token": token, "bytes": 32 * 24 * 4}, reply
    pixels = output.read_bytes()
    assert len(pixels) == 32 * 24 * 4
    for offset in range(0, len(pixels), 4):
        actual = pixels[offset:offset + 4]
        assert all(abs(a - b) <= 4 for a, b in zip(actual, pixel)), (actual, pixel)


def solid_qoi(path, width, height):
    runs, remainder = divmod(width * height - 1, 62)
    data = b"qoif" + struct.pack(">IIBB", width, height, 3, 0) + b"\xfe\xff\x00\x00"
    data += b"\xfd" * runs
    if remainder:
        data += bytes([0xC0 + remainder - 1])
    path.write_bytes(data + b"\x00" * 7 + b"\x01")


def check_photo_limits(directory):
    initialize()
    photo48 = (SAMPLE.parent / "red-48mp.heic").resolve()
    photo50 = (SAMPLE.parent / "red-50mp.heic").resolve()
    view48 = open_image(48, photo48, (8064, 6048))
    view50 = open_image(50, photo50, (8192, 6144))
    check_red_tiles(view48, (8064, 6048), directory)
    check_red_tiles(view50, (8192, 6144), directory)

    # Replacing a snapshot excludes its old pixels from the persistent cache budget.
    view48 = mount_image(48, photo48, (8064, 6048), snapshot=2, revert=True)
    send("viewTile", view48 | {"snapshot": 1}, 4)
    assert receive()["error"]["code"] == -32002

    open_image(49, photo48, None)
    send("releaseView", view50)
    reopened = mount_image(49, photo48, (8064, 6048))
    check_red_tiles(reopened, (8064, 6048), directory)

    # A failed replacement leaves the previous snapshot available for rendering.
    truncated = directory / "truncated.heic"
    truncated.write_bytes(photo48.read_bytes()[:32])
    mount_image(48, truncated, None, snapshot=3, revert=True, error_code=-32007)
    check_red_tiles(view48, (8064, 6048), directory)

    send("pageClosed", {"page": "preview", "tab": 48})
    view50 = mount_image(50, photo50, (8192, 6144), snapshot=2)
    check_red_tiles(view50, (8192, 6144), directory)
    send("exit", {})


def check_cache_boundary(directory):
    initialize()
    exact = directory / "exact-limit.qoi"
    solid_qoi(exact, 8192, 8192)
    first = open_image(1, exact, (8192, 8192))
    open_image(2, exact, (8192, 8192))
    small = (SAMPLE.parent / "red.heic").resolve()
    open_image(3, small, None)
    send("releaseView", first)
    mount_image(3, small, (16, 16))
    too_large = directory / "over-limit.qoi"
    solid_qoi(too_large, 8193, 8192)
    open_image(4, too_large, None)
    send("exit", {})


def check_host_limits(directory):
    initialize({"pageSide": 4096, "fileBytes": 256 << 20})
    photo48 = (SAMPLE.parent / "red-48mp.heic").resolve()
    open_image(1, photo48, None)
    small = (SAMPLE.parent / "red.heic").resolve()
    open_image(2, small, (16, 16))
    send("exit", {})


def check_host_file_limit(directory):
    small = (SAMPLE.parent / "red.heic").resolve()
    initialize({"fileBytes": small.stat().st_size})
    photo48 = (SAMPLE.parent / "red-48mp.heic").resolve()
    open_image(1, photo48, None)
    open_image(2, small, (16, 16))
    send("exit", {})


def check_cancelled_replacement(directory):
    initialize()
    small = (SAMPLE.parent / "red.heic").resolve()
    view = open_image(1, small, (16, 16))
    large = (SAMPLE.parent / "red-50mp.heic").resolve()
    content = {"token": 800, "path": str(large), "remote": None, "bytes": large.stat().st_size}
    replacement = {"page": "preview", "tab": 1, "view": 1, "snapshot": 2, "version": 1, "content": content}
    # Flush both messages together so cancellation cannot be delayed by the
    # test process being descheduled between writes.
    send("revert", replacement, 800, flush=False)
    send("$/cancelRequest", {"id": 800})
    reply = receive()
    assert reply["id"] == 800 and reply["error"]["code"] == -32800, reply
    check_red_tiles(view, (16, 16), directory)
    # A subsequent replacement must still work after the cancelled request.
    mount_image(1, small, (16, 16), snapshot=3, revert=True)
    send("exit", {})


if __name__ == "__main__":
    with TemporaryDirectory() as folder:
        for scenario in (
            check, check_photo_limits, check_cache_boundary, check_host_limits, check_host_file_limit,
            check_cancelled_replacement,
        ):
            with subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
                try:
                    scenario(Path(folder).resolve())
                    assert process.wait(timeout=5) == 0
                    print(f"{scenario.__name__}: passed", flush=True)
                finally:
                    if process.poll() is None:
                        process.kill()
