"""Stage only the native CPU runtime from Microsoft's pinned distributions."""
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import sys
from urllib.error import URLError
from urllib.request import urlopen
from zipfile import ZipFile

VERSION = "1.32.0"
AAR = "8e8dbb412ed4939675a157702f0c1e3621b436a645af7f7244536ac20bfad628"
WHEELS = {
    ("Darwin", "arm64"): ("d52510bbbcc880c13b826f7d75cdf33ac5cf0bb864d960000fc29ce73f0cb83e", "libonnxruntime.dylib"),
    ("Linux", "x86_64"): ("99e1074c4b2197accd5073052a465361be17b89c093b8ffb6e6bd8f986c52df8", "libonnxruntime.so"),
    ("Linux", "aarch64"): ("e36c187006e7a7c8b8d6d57f1a209dd63f52430dca6c282b177718ad6b841054", "libonnxruntime.so"),
    ("Windows", "amd64"): ("efe7456952c243a05a53d5b8732953625144642c2f3989094277f6217f0c0c40", "onnxruntime.dll"),
    ("Windows", "arm64"): ("64d394c69d561af3efd4d4f49dcac8f11d0ce135a20701c16d53b74056cd4cf8", "onnxruntime.dll"),
}


def fetch(url):
    with urlopen(url, timeout=90) as response:
        return response.read(100 << 20)


def stage(dest, abi=None):
    if abi:
        digest, name = AAR, "libonnxruntime.so"
        cached = os.environ.get("ORT_ANDROID_AAR")
        path = f"com/microsoft/onnxruntime/onnxruntime-android/{VERSION}/onnxruntime-android-{VERSION}.aar"
        if cached:
            data = Path(cached).read_bytes()
        else:
            try:
                data = fetch("https://repo.maven.apache.org/maven2/" + path)
            except URLError:
                data = fetch("https://maven-central.storage-download.googleapis.com/maven2/" + path)
        source = f"jni/{abi}/{name}"
    else:
        digest, name = WHEELS[platform.system(), platform.machine().lower()]
        release = json.loads(fetch(f"https://pypi.org/pypi/onnxruntime/{VERSION}/json"))
        url = next(f["url"] for f in release["urls"] if f["digests"]["sha256"] == digest)
        data = fetch(url)
        filename = {"Darwin": f"libonnxruntime.{VERSION}.dylib", "Linux": f"libonnxruntime.so.{VERSION}"}
        source = "onnxruntime/capi/" + filename.get(platform.system(), name)
    if hashlib.sha256(data).hexdigest() != digest:
        raise SystemExit("ONNX Runtime checksum mismatch")
    dest.mkdir(parents=True, exist_ok=True)
    with ZipFile(io.BytesIO(data)) as package:
        (dest / name).write_bytes(package.read(source))
        if not abi:
            for notice in ("LICENSE", "ThirdPartyNotices.txt"):
                (dest / ("onnxruntime-" + notice)).write_bytes(package.read("onnxruntime/" + notice))


if __name__ == "__main__":
    stage(Path(sys.argv[1]), *sys.argv[2:])
