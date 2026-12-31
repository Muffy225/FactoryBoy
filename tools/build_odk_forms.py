#!/usr/bin/env python3
"""Build the FactoryBoy ODK Collect forms (XLSX, XForm XML) and synthetic media.

Usage (from the repository root or any other directory):

    python tools/build_odk_forms.py
    python tools/build_odk_forms.py --validate
    python tools/build_odk_forms.py --validate --odk-validate-jar PATH
    python tools/build_odk_forms.py --out-dir PATH
    python tools/build_odk_forms.py --force

Outputs (default under ``integrations/odk/``):

    factoryboy_breakdown.xlsx / factoryboy_breakdown.xml
    factoryboy_breakdown_correction.xlsx / factoryboy_breakdown_correction.xml
    media/assets.csv, media/reporters.csv, media/categories.csv

Existing ``media/*.csv`` files are kept unless ``--force`` is passed, so
private per-factory lists are not silently overwritten with synthetic
placeholders.

The checked-in media CSVs are synthetic placeholders only. Real per-factory
asset, reporter, and category lists are generated privately and must never be
committed (no phone numbers, customer names, or other personal data).

Requirements:
- Python 3.9+
- openpyxl (XLSX authoring) and pyxform (XLSX -> XForm conversion)
- For ``--validate``: Java plus the ODK Validate jar. By default the script
  looks for ``ODK_Validate.jar`` inside the installed pyxform package (pass
  ``--odk-validate-jar PATH`` to override).

pyxform's own ``validate=True`` mode is deliberately not used: on this Windows
environment it fails with an empty ``ODKValidateError`` (pyxform strips the
environment when invoking Java). The script converts with ``validate=False``
and runs the ODK Validate jar directly with
``java -Djava.awt.headless=true -jar <jar> <xml>`` instead.

The script is offline and deterministic: workbook metadata uses a fixed
timestamp, CSVs and XML are written with LF line endings, and no network or
ODK Central access happens here.
"""

from __future__ import annotations

import argparse
import csv
import datetime as _dt
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT_DIR = REPO_ROOT / "integrations" / "odk"

# Fixed workbook metadata timestamp so repeated builds produce the same files.
FIXED_TIMESTAMP = _dt.datetime(2026, 12, 31, 0, 0, 0)
# Fixed zip entry timestamp for the XLSX containers (openpyxl otherwise stamps
# each zip entry with the current local time).
FIXED_ZIP_DATE_TIME = (2026, 12, 31, 0, 0, 0)

# Bump BOTH form versions whenever a form definition or its media lists change.
FORM_VERSION = "2026123101"

# XLSForm "survey" sheet columns used by these forms.
SURVEY_HEADERS = [
    "type",
    "name",
    "label",
    "hint",
    "required",
    "required_message",
    "calculation",
    "constraint",
    "constraint_message",
    "appearance",
    "parameters",
    "relevance",
    "default",
]

# Synthetic placeholder media. Filenames are the attachment basenames that the
# XForm references via jr://file-csv/<name>.csv, so they must stay exactly:
# assets.csv, reporters.csv, categories.csv. Header is always name,label.
MEDIA_FILES = {
    "assets.csv": [
        ["name", "label"],
        ["fb-syn-001", "Pump 1 (synthetic)"],
        ["fb-syn-002", "Compressor 2 (synthetic)"],
    ],
    "reporters.csv": [
        ["name", "label"],
        ["R01", "Reporter 01 (synthetic)"],
        ["R02", "Reporter 02 (synthetic)"],
    ],
    "categories.csv": [
        ["name", "label"],
        ["mechanical", "Mechanical"],
        ["electrical", "Electrical"],
        ["other", "Other"],
    ],
}

# Asset list validity checks shared by the main and correction forms.
# The effective asset code is the manual selection when one was chosen,
# otherwise the scanned QR code. ``asset_manual`` becomes required when the
# scanned QR is empty or is not present in assets.csv, so an operator can
# always fall back to the configured list when a label is damaged or unreadable.
_ASSET_VALID = "count(instance('assets')/root/item[name = ${qr_code}]) = 1"
_QR_INVALID = f"string-length(${{qr_code}}) = 0 or {_ASSET_VALID} = false()"

MAIN_SURVEY = [
    ["start", "start", "", "", "", "", "", "", "", "", "", "", ""],
    ["end", "end", "", "", "", "", "", "", "", "", "", "", ""],
    [
        "select_one_from_file reporters.csv",
        "reporter",
        "Who is reporting?",
        "Select your name.",
        "yes",
        "Select your name.",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    ["begin_group", "asset_group", "Asset", "", "", "", "", "", "", "field-list", "", "", ""],
    [
        "barcode",
        "qr_code",
        "Scan the asset QR label",
        "Tap Scan and point at the label. If it will not scan, choose the asset below.",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "select_one_from_file assets.csv",
        "asset_manual",
        "Or choose the asset from the list",
        "Only if the QR label cannot be scanned.",
        _QR_INVALID,
        "Choose the asset from the list, or scan a valid QR label.",
        "",
        "string-length(.) > 0 and count(instance('assets')/root/item[name = .]) = 1",
        "Choose an asset from the list.",
        "",
        "",
        "",
        "",
    ],
    ["end_group", "asset_group", "", "", "", "", "", "", "", "", "", "", ""],
    [
        "calculate",
        "asset_code",
        "",
        "",
        "",
        "",
        "if(string-length(${asset_manual}) > 0, ${asset_manual}, ${qr_code})",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "calculate",
        "asset_label",
        "",
        "",
        "",
        "",
        "instance('assets')/root/item[name = ${asset_code}]/label",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "note",
        "asset_confirmed",
        "Asset: ${asset_label}",
        "Check this is the machine with the problem. If it is wrong, scan again or choose from the list.",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        "string-length(${asset_label}) > 0",
        "",
    ],
    [
        "select_one_from_file categories.csv",
        "category",
        "Category",
        "",
        "yes",
        "Choose a category.",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "text",
        "description",
        "Describe the problem",
        "Do not include names, phone numbers or customer details.",
        "yes",
        "Describe the problem.",
        "",
        "string-length(normalize-space(.)) > 0",
        "Describe the problem.",
        "multiline",
        "",
        "",
        "",
    ],
    [
        "image",
        "photo",
        "Photo of the problem",
        "Take a new photo. Keep faces, ID cards and whiteboards out of the photo.",
        "yes",
        "Take a photo.",
        "",
        "",
        "",
        "new",
        "max-pixels=1024",
        "",
        "",
    ],
    [
        "dateTime",
        "occurred_at",
        "When did the breakdown happen?",
        "Defaults to now. Change only if it started earlier.",
        "yes",
        "Enter when the breakdown happened.",
        "",
        ". <= now()",
        "The time cannot be in the future.",
        "",
        "",
        "",
        "now()",
    ],
]

MAIN_CHOICES = [
    ["list_name", "name", "label"],
]

_CORR_ASSET_VALID = "count(instance('assets')/root/item[name = ${corrected_qr}]) = 1"
_CORR_QR_INVALID = (
    f"string-length(${{corrected_qr}}) = 0 or {_CORR_ASSET_VALID} = false()"
)

# The correction form is a separate xmlFormId so the main breakdown forwarding
# workflow does not treat a correction as a new breakdown. It never edits the
# original submission; it references the original instanceID and only asks
# for the fields being corrected (chosen via correction_fields).
CORRECTION_SURVEY = [
    ["start", "start", "", "", "", "", "", "", "", "", "", "", ""],
    ["end", "end", "", "", "", "", "", "", "", "", "", "", ""],
    [
        "text",
        "original_instance_id",
        "Original submission ID",
        "Copy the submission ID from the original report (it starts with uuid:).",
        "yes",
        "Enter the original submission ID.",
        "",
        "regex(., '^[A-Za-z0-9._:-]{1,196}$')",
        "Enter the original submission ID exactly as shown.",
        "",
        "",
        "",
        "",
    ],
    [
        "select_one_from_file reporters.csv",
        "reporter",
        "Who is reporting this correction?",
        "Select your name.",
        "yes",
        "Select your name.",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "select_multiple correction_fields",
        "correction_fields",
        "What are you correcting?",
        "Choose every part of the original report you are correcting.",
        "yes",
        "Choose at least one part to correct.",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "begin_group",
        "corrected_asset_group",
        "Corrected asset",
        "",
        "",
        "",
        "",
        "",
        "",
        "field-list",
        "",
        "selected(${correction_fields}, 'asset')",
        "",
    ],
    [
        "barcode",
        "corrected_qr",
        "Scan the correct asset QR label",
        "Tap Scan and point at the label. If it will not scan, choose the asset below.",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "select_one_from_file assets.csv",
        "corrected_asset_manual",
        "Or choose the correct asset from the list",
        "Only if the QR label cannot be scanned.",
        _CORR_QR_INVALID,
        "Choose the asset from the list, or scan a valid QR label.",
        "",
        "string-length(.) > 0 and count(instance('assets')/root/item[name = .]) = 1",
        "Choose an asset from the list.",
        "",
        "",
        "",
        "",
    ],
    ["end_group", "corrected_asset_group", "", "", "", "", "", "", "", "", "", "", ""],
    [
        "calculate",
        "corrected_asset_code",
        "",
        "",
        "",
        "",
        "if(string-length(${corrected_asset_manual}) > 0, ${corrected_asset_manual}, ${corrected_qr})",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "calculate",
        "corrected_asset_label",
        "",
        "",
        "",
        "",
        "instance('assets')/root/item[name = ${corrected_asset_code}]/label",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    [
        "note",
        "corrected_asset_confirmed",
        "Corrected asset: ${corrected_asset_label}",
        "Check this is the right machine. If it is wrong, scan again or choose from the list.",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        "string-length(${corrected_asset_label}) > 0",
        "",
    ],
    [
        "select_one_from_file categories.csv",
        "corrected_category",
        "Corrected category",
        "",
        "yes",
        "Choose a category.",
        "",
        "",
        "",
        "",
        "",
        "selected(${correction_fields}, 'category')",
        "",
    ],
    [
        "text",
        "corrected_description",
        "Corrected description",
        "Do not include names, phone numbers or customer details.",
        "yes",
        "Describe the corrected problem.",
        "",
        "string-length(normalize-space(.)) > 0",
        "Describe the corrected problem.",
        "multiline",
        "",
        "selected(${correction_fields}, 'description')",
        "",
    ],
    [
        "image",
        "corrected_photo",
        "Corrected photo",
        "Take a new photo that replaces the original. Keep faces, ID cards and whiteboards out of the photo.",
        "yes",
        "Take a photo.",
        "",
        "",
        "",
        "new",
        "max-pixels=1024",
        "selected(${correction_fields}, 'photo')",
        "",
    ],
    [
        "text",
        "correction_reason",
        "Why is this correction needed?",
        "Say what was wrong and what changed.",
        "yes",
        "Give a reason for the correction.",
        "",
        "string-length(normalize-space(.)) > 0",
        "Give a reason for the correction.",
        "multiline",
        "",
        "",
        "",
    ],
    [
        "dateTime",
        "corrected_at",
        "When are you making this correction?",
        "Defaults to now.",
        "yes",
        "Enter when the correction was made.",
        "",
        ". <= now()",
        "The time cannot be in the future.",
        "",
        "",
        "",
        "now()",
    ],
]

CORRECTION_CHOICES = [
    ["list_name", "name", "label"],
    ["correction_fields", "asset", "Asset"],
    ["correction_fields", "category", "Category"],
    ["correction_fields", "description", "Description"],
    ["correction_fields", "photo", "Photo"],
]

# Form definitions. form_id is the stable xmlFormId in ODK Central; keep it
# stable across versions so submissions stay attributable to the same form.
FORMS = [
    {
        "name": "factoryboy_breakdown",
        "title": "FactoryBoy Breakdown Report",
        "form_id": "factoryboy_breakdown",
        "version": FORM_VERSION,
        "instance_name": "concat(${asset_label}, ' - ', ${occurred_at})",
        "survey": MAIN_SURVEY,
        "choices": MAIN_CHOICES,
    },
    {
        "name": "factoryboy_breakdown_correction",
        "title": "FactoryBoy Breakdown Correction",
        "form_id": "factoryboy_breakdown_correction",
        "version": FORM_VERSION,
        "instance_name": "concat('Correction - ', ${original_instance_id})",
        "survey": CORRECTION_SURVEY,
        "choices": CORRECTION_CHOICES,
    },
]


class BuildError(Exception):
    """Expected build failure with an actionable message."""


def _require_pyxform():
    try:
        from pyxform.xls2xform import convert
    except ImportError as exc:
        raise BuildError(
            "pyxform is required to convert XLSX to XForm XML. "
            "Install the tested versions with: "
            "python -m pip install openpyxl==3.1.5 pyxform==5.0.0 "
            f"(import error: {exc})"
        ) from exc
    return convert


def _require_openpyxl():
    try:
        from openpyxl import Workbook
    except ImportError as exc:
        raise BuildError(
            "openpyxl is required to write the XLSX forms. "
            "Install the tested versions with: "
            "python -m pip install openpyxl==3.1.5 pyxform==5.0.0 "
            f"(import error: {exc})"
        ) from exc
    return Workbook


def write_csv_lf(path: Path, rows: list[list[str]]) -> None:
    """Write a CSV with LF line endings (no CRLF translation)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="") as handle:
        csv.writer(handle, lineterminator="\n").writerows(rows)


def write_text_lf(path: Path, text: str) -> None:
    """Write UTF-8 text with LF line endings and a single final newline."""
    path.parent.mkdir(parents=True, exist_ok=True)
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    if not text.endswith("\n"):
        text += "\n"
    with open(path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(text)


def write_xlsx(path: Path, form: dict) -> None:
    """Write one ODK XLSForm workbook (survey, choices, settings sheets)."""
    Workbook = _require_openpyxl()
    workbook = Workbook()
    workbook.properties.creator = "FactoryBoy build_odk_forms.py"
    workbook.properties.lastModifiedBy = "FactoryBoy build_odk_forms.py"
    workbook.properties.created = FIXED_TIMESTAMP
    workbook.properties.modified = FIXED_TIMESTAMP

    survey = workbook.active
    survey.title = "survey"
    survey.append(SURVEY_HEADERS)
    for row in form["survey"]:
        survey.append(row)

    choices = workbook.create_sheet("choices")
    for row in form["choices"]:
        choices.append(row)

    settings = workbook.create_sheet("settings")
    settings.append(["form_title", "form_id", "version", "instance_name", "default_language"])
    settings.append(
        [form["title"], form["form_id"], form["version"], form["instance_name"], "English (en)"]
    )

    path.parent.mkdir(parents=True, exist_ok=True)
    workbook.save(path)
    _normalize_xlsx_zip(path)


def _normalize_xlsx_zip(path: Path) -> None:
    """Rewrite the XLSX zip with fixed timestamps for reproducible bytes.

    openpyxl stamps zip entries and ``dcterms:modified`` in docProps/core.xml
    with the current time on save, so both are pinned here.
    """
    fixed_w3cdtf = b"2026-12-31T00:00:00Z"
    core_pattern = re.compile(
        rb"(<dcterms:(?:created|modified)[^>]*>)[^<]*(</dcterms:(?:created|modified)>)"
    )
    with zipfile.ZipFile(path, "r") as source:
        entries = [(info.filename, source.read(info.filename)) for info in source.infolist()]
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as target:
        for name, data in entries:
            if name == "docProps/core.xml":
                data = core_pattern.sub(rb"\g<1>" + fixed_w3cdtf + rb"\g<2>", data)
            info = zipfile.ZipInfo(name, date_time=FIXED_ZIP_DATE_TIME)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 0
            info.external_attr = 0o600 << 16
            target.writestr(info, data)


def convert_xlsx_to_xml(xlsx_path: Path, xml_path: Path, convert) -> list[str]:
    """Convert an XLSX form to XForm XML with pyxform; return any warnings."""
    # validate=False: pyxform's built-in validator invocation fails on this
    # Windows environment; validation runs separately via the ODK Validate jar.
    result = convert(str(xlsx_path), validate=False, pretty_print=True)
    write_text_lf(xml_path, result.xform)
    return list(result.warnings or [])


def locate_odk_validate_jar(explicit: str | None) -> Path:
    """Return the ODK Validate jar path from --odk-validate-jar or pyxform."""
    if explicit:
        jar = Path(explicit).expanduser().resolve()
        if not jar.is_file():
            raise BuildError(
                f"ODK Validate jar not found at '{explicit}'. "
                "Pass a valid path with --odk-validate-jar PATH."
            )
        return jar

    try:
        import pyxform
    except ImportError as exc:
        raise BuildError(f"pyxform is required to locate ODK_Validate.jar: {exc}") from exc

    jar = (
        Path(pyxform.__file__).resolve().parent
        / "validators"
        / "odk_validate"
        / "bin"
        / "ODK_Validate.jar"
    )
    if not jar.is_file():
        raise BuildError(
            f"ODK Validate jar not found inside the installed pyxform package ({jar}). "
            "Pass --odk-validate-jar PATH or omit --validate."
        )
    return jar


def validate_xform(xml_path: Path, jar: Path, java_exe: str) -> bool:
    """Run ODK Validate directly against one XForm XML file."""
    cmd = [java_exe, "-Djava.awt.headless=true", "-jar", str(jar), str(xml_path)]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True)
    except OSError as exc:
        print(f"error: could not run Java ({java_exe}): {exc}", file=sys.stderr)
        return False
    if proc.stdout.strip():
        print(proc.stdout.strip())
    if proc.stderr.strip():
        print(proc.stderr.strip())
    if proc.returncode != 0:
        print(
            f"error: ODK Validate failed for {xml_path.name} (exit {proc.returncode})",
            file=sys.stderr,
        )
        return False
    return True


def build(out_dir: Path, validate: bool, jar_path: str | None, force: bool = False) -> int:
    convert = _require_pyxform()
    _require_openpyxl()  # fail early if openpyxl is missing

    out_dir = out_dir.resolve()
    media_dir = out_dir / "media"
    out_dir.mkdir(parents=True, exist_ok=True)
    media_dir.mkdir(parents=True, exist_ok=True)

    print(f"Building ODK forms into {out_dir}")

    written_media = 0
    kept_media = 0
    for filename, rows in MEDIA_FILES.items():
        media_path = media_dir / filename
        if media_path.exists() and not force:
            print(
                f"  kept existing media/{filename} "
                "(use --force to overwrite with synthetic placeholders)"
            )
            kept_media += 1
            continue
        write_csv_lf(media_path, rows)
        print(f"  wrote media/{filename}")
        written_media += 1

    failures = 0
    xml_paths: list[Path] = []

    for form in FORMS:
        xlsx_path = out_dir / f"{form['name']}.xlsx"
        xml_path = out_dir / f"{form['name']}.xml"
        write_xlsx(xlsx_path, form)
        print(f"  wrote {xlsx_path.name}")

        try:
            warnings = convert_xlsx_to_xml(xlsx_path, xml_path, convert)
        except Exception as exc:  # pyxform raises several exception types
            print(
                f"error: pyxform conversion failed for {xlsx_path.name}: {exc}",
                file=sys.stderr,
            )
            failures += 1
            continue

        print(f"  wrote {xml_path.name}")
        if warnings:
            print(f"  pyxform warnings for {form['name']} ({len(warnings)}):", file=sys.stderr)
            for warning in warnings:
                print(f"    - {warning}", file=sys.stderr)
            failures += 1
        else:
            print(f"  pyxform warnings for {form['name']}: none")
        xml_paths.append(xml_path)

    if validate and failures == 0:
        java_exe = shutil.which("java")
        if not java_exe:
            print(
                "error: --validate requires Java on PATH (java was not found). "
                "Install Java or omit --validate.",
                file=sys.stderr,
            )
            return 1
        jar = locate_odk_validate_jar(jar_path)
        print(f"Validating with ODK Validate jar: {jar}")
        for xml_path in xml_paths:
            print(f"Validating {xml_path.name} ...")
            if not validate_xform(xml_path, jar, java_exe):
                failures += 1

    if failures:
        print(f"Build FAILED ({failures} problem(s)).", file=sys.stderr)
        return 1
    print(
        f"Build complete: 2 XLSX forms, 2 XForm XML files, "
        f"{written_media} media CSV(s) written, {kept_media} kept."
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Build the FactoryBoy ODK breakdown and correction forms (XLSX + XForm XML) "
            "and, when missing, synthetic media CSVs."
        )
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=DEFAULT_OUT_DIR,
        help="Output directory for XLSX/XML files and the media/ subdirectory "
        f"(default: {DEFAULT_OUT_DIR.relative_to(REPO_ROOT).as_posix()}).",
    )
    parser.add_argument(
        "--validate",
        action="store_true",
        help="Validate each generated XForm with the ODK Validate jar (requires Java).",
    )
    parser.add_argument(
        "--odk-validate-jar",
        metavar="PATH",
        default=None,
        help="Path to ODK_Validate.jar; defaults to the jar bundled with pyxform. "
        "Implies --validate.",
    )
    parser.add_argument(
        "--force",
        action="store_true",
        help="Overwrite existing media/*.csv files with the synthetic placeholder lists.",
    )
    args = parser.parse_args(argv)
    validate = args.validate or args.odk_validate_jar is not None
    try:
        return build(args.out_dir, validate, args.odk_validate_jar, force=args.force)
    except BuildError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
