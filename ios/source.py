"""Generate sidestore.json for the unsigned IPA shipped with a GitHub release."""
import hashlib
import json
import plistlib
import sys
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import quote
from zipfile import ZipFile

repo = "codingD4vy/readest-native"
site = f"https://github.com/{repo}"
icon = f"https://raw.githubusercontent.com/{repo}/main/mobile/res/mipmap-xxxhdpi/ic_launcher_foreground.png"


def source(ipa):
    with ZipFile(ipa) as archive:
        root = "Payload/Readest.app/"
        info = plistlib.loads(archive.read(root + "Info.plist"))
        archive.getinfo(root + info["CFBundleExecutable"])
        if any("_CodeSignature/" in name or name.endswith((".mobileprovision", ".appex/")) for name in archive.namelist()):
            raise ValueError("Review entitlements before distributing a signed app or extension")
    if info.get("CFBundleSupportedPlatforms", ["iPhoneOS"]) != ["iPhoneOS"]:
        raise ValueError("Expected an iOS device IPA")
    version = info["CFBundleShortVersionString"]
    date = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    url = f"{site}/releases/download/v{quote(version, safe='')}/{quote(ipa.name)}"
    size = ipa.stat().st_size
    digest = hashlib.sha256()
    with ipa.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    privacy = {key: value for key, value in info.items() if key.endswith("UsageDescription")}
    build = dict(version=version, buildVersion=info["CFBundleVersion"], date=date,
                 downloadURL=url, size=size, sha256=digest.hexdigest(), minOSVersion=info["MinimumOSVersion"])
    app = dict(name="Readest Native", bundleIdentifier=info["CFBundleIdentifier"], developerName="codingD4vy",
               localizedDescription="Read EPUBs and PDFs on iPhone and iPad with adjustable type, PDF reflow and Read Aloud.",
               iconURL=icon, versions=[build], appPermissions=dict(entitlements=[], privacy=privacy),
               version=version, versionDate=date, downloadURL=url, size=size)
    return dict(name="Readest Native", identifier="com.github.codingD4vy.readest-native",
                sourceURL=f"{site}/releases/latest/download/sidestore.json",
                website=site, iconURL=icon, apps=[app], news=[])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: python3 ios/source.py path/to/release.ipa > sidestore.json")
    print(json.dumps(source(Path(sys.argv[1])), indent=2))
