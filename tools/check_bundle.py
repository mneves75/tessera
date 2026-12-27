"""Checks a built Tessera.app for its man page, signed and sandboxed extensions, App Intents
metadata, imported session type, and declared Services. `build.sh` runs it on every bundle.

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
    "ExtractLinesContaining": "Extract Lines Containing",
    "DeleteLinesContaining": "Delete Lines Containing",
    "ProcessDuplicateLines": "Process Duplicate Lines",
    "TransformText": "Transform Text",
}
MAIN_INTENTS = {
    "GetFrontDocumentText": "Get Front Document Text",
    "SetFrontDocumentText": "Set Front Document Text",
    "SetFrontDocumentSelectionRange": "Set Front Document Selection Range",
}


def intent_actions(bundle: Path) -> dict:
    path = bundle / "Contents/Resources/Metadata.appintents/extract.actionsdata"
    return json.loads(path.read_text()).get("actions", {}) if path.is_file() else {}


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
    need((contents / "Resources/Assets.car").is_file(), "Contents/Resources/Assets.car")
    need((contents / "Resources/AppIcon.icns").is_file(), "Contents/Resources/AppIcon.icns")
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    need(info.get("CFBundleIconName") == "AppIcon", "CFBundleIconName == AppIcon")
    need(info.get("CFBundleIconFile") == "AppIcon", "CFBundleIconFile == AppIcon")
    need(info.get("ATSApplicationFontsPath") == "Fonts", "app-scoped font resource path")
    for key in (
        "NSDownloadsFolderUsageDescription",
        "NSDesktopFolderUsageDescription",
        "NSDocumentsFolderUsageDescription",
        "NSRemovableVolumesUsageDescription",
    ):
        value = info.get(key)
        need(
            isinstance(value, str) and "Tessera" in value and "Notepad++" not in value,
            f"{key} describes Tessera access",
        )
    doc_types = info.get("CFBundleDocumentTypes", [])
    need(
        all(entry.get("LSHandlerRank") != "Owner" for entry in doc_types),
        "CFBundleDocumentTypes has no Owner rank",
    )
    need(
        any(
            "public.folder" in entry.get("LSItemContentTypes", [])
            and entry.get("LSHandlerRank") == "Alternate"
            for entry in doc_types
        ),
        "CFBundleDocumentTypes includes public.folder with Alternate rank",
    )
    lproj_dirs = [
        path
        for path in (contents / "Resources").iterdir()
        if path.is_dir() and path.name.endswith(".lproj")
    ]
    need(
        (contents / "Resources/en.lproj/InfoPlist.strings").is_file()
        and (contents / "Resources/pt-BR.lproj/InfoPlist.strings").is_file()
        and len(lproj_dirs) >= 90,
        "Contents/Resources contains BCP-47 .lproj/InfoPlist.strings stubs",
    )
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
        found = {
            name: action.get("title", {}).get("key")
            for name, action in intent_actions(intents).items()
        }
        need(found == INTENTS, f"Metadata.appintents names {INTENTS}, not {found}")

    main_actions = intent_actions(app)
    found_main = {name: action.get("title", {}).get("key") for name, action in main_actions.items()}
    need(found_main == MAIN_INTENTS, f"main app Metadata.appintents expected {MAIN_INTENTS}, found {found_main}")
    for name, action in main_actions.items():
        need(action.get("openAppWhenRun") is True, f"{name} opens the front app")
        need(action.get("supportedModes") == 2, f"{name} runs in the foreground immediately")
        need(action.get("authenticationPolicy") == 2, f"{name} requires local-device authentication")
        availability = action.get("availabilityAnnotations", {}).get("LNPlatformNameMACOS", {})
        need(availability.get("introducedVersion") == "13.0", f"{name} is available from macOS 13")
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
