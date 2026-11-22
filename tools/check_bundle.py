"""Checks a built Tessera.app for what needs no registration to prove (MAC-CLI-1, MAC-QL-1,
MAC-INT-2, MAC-SVC-1): the man page, both app extensions with their Info.plist, sandbox
entitlements and signature, the App Intents metadata naming the two intents, the imported
session type and the text service. `build.sh` runs it on every bundle it builds.

    python3 -I tools/check_bundle.py <Tessera.app>
"""

import json
import plistlib
import subprocess
import sys
from pathlib import Path

SESSION_TYPE = "com.mneves.tessera.npp-session"
INTENTS = {
    "OpenInTessera": "Open in Tessera",
    "NewTesseraDocumentWithText": "New Tessera document with text",
    "SortLines": "Sort Lines",
    "ReplaceAllInText": "Replace All in Text",
}


def entitlements(bundle: Path) -> dict:
    out = subprocess.run(
        ["codesign", "-d", "--entitlements", "-", "--xml", str(bundle)],
        capture_output=True, check=True,
    ).stdout
    return plistlib.loads(out) if out.strip() else {}


def check(app: Path) -> list[str]:
    problems = []

    def need(condition: bool, what: str) -> None:
        if not condition:
            problems.append(what)

    contents = app / "Contents"
    need((contents / "Resources/tessera.1").is_file(), "Contents/Resources/tessera.1")
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    need(info.get("ATSApplicationFontsPath") == "Fonts", "app-scoped font resource path")
    fonts = contents / "Resources/Fonts"
    for name in ("Lilex-Regular.ttf", "Lilex-Bold.ttf", "Lilex-Italic.ttf", "Lilex-BoldItalic.ttf", "OFL.txt"):
        need((fonts / name).is_file(), f"Contents/Resources/Fonts/{name}")
    imported = [t.get("UTTypeIdentifier") for t in info.get("UTImportedTypeDeclarations", [])]
    need(SESSION_TYPE in imported, f"the app imports {SESSION_TYPE}")
    exported = [t.get("UTTypeIdentifier") for t in info.get("UTExportedTypeDeclarations", [])]
    need(SESSION_TYPE not in exported, f"the app does not export {SESSION_TYPE}")
    services = {s.get("NSMessage"): s for s in info.get("NSServices", [])}
    need(
        services.get("newDocumentWithSelection", {}).get("NSSendTypes") == ["public.utf8-plain-text"],
        "the selected-text service accepts text",
    )
    need(
        services.get("openFiles", {}).get("NSSendFileTypes") == ["public.data"],
        "the file service accepts Finder files",
    )

    preview = contents / "PlugIns/TesseraPreview.appex"
    intents = contents / "Extensions/TesseraIntents.appex"
    for bundle in (preview, intents):
        if not (bundle / "Contents/Info.plist").is_file():
            need(False, f"{bundle.relative_to(app)}")
            continue
        need(
            entitlements(bundle).get("com.apple.security.app-sandbox") is True,
            f"{bundle.name} is sandboxed",
        )
    if (preview / "Contents/Info.plist").is_file():
        extension = plistlib.loads((preview / "Contents/Info.plist").read_bytes())["NSExtension"]
        need(
            extension.get("NSExtensionPointIdentifier") == "com.apple.quicklook.preview",
            "the preview's extension point",
        )
        need(
            extension.get("NSExtensionAttributes", {}).get("QLSupportedContentTypes")
            == [SESSION_TYPE],
            f"the preview claims {SESSION_TYPE} alone",
        )
    if (intents / "Contents/Info.plist").is_file():
        attributes = plistlib.loads((intents / "Contents/Info.plist").read_bytes())
        need(
            attributes.get("EXAppExtensionAttributes", {}).get("EXExtensionPointIdentifier")
            == "com.apple.appintents-extension",
            "the intents' extension point",
        )
        actions = intents / "Contents/Resources/Metadata.appintents/extract.actionsdata"
        found = {}
        if actions.is_file():
            data = json.loads(actions.read_text())
            found = {
                name: action.get("title", {}).get("key")
                for name, action in data.get("actions", {}).items()
            }
        need(found == INTENTS, f"Metadata.appintents names {INTENTS}, not {found}")
    verify = subprocess.run(
        ["codesign", "--verify", "--deep", "--strict", str(app)], capture_output=True, text=True
    )
    need(verify.returncode == 0, f"codesign --verify --deep --strict: {verify.stderr.strip()}")
    return problems


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    problems = check(Path(sys.argv[1]))
    for problem in problems:
        print(f"check_bundle.py: missing or wrong: {problem}", file=sys.stderr)
    if not problems:
        print(f"checked {sys.argv[1]}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
