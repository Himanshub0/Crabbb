"""Crabb's smallest useful offline prototype.

This module intentionally starts after speech recognition. It turns a raw
transcript into text that is pleasant to paste, without network access,
telemetry, or transcript logging.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path


# Keep this conservative: filler removal must not rewrite a user's meaning.
_FILLERS = re.compile(r"\b(?:um+|uh+|er+|hmm+)\b[,.]?", re.IGNORECASE)
_SPACE_BEFORE_PUNCTUATION = re.compile(r"\s+([,.!?;:])")
_MULTIPLE_SPACES = re.compile(r"[ \t]{2,}")


def clean_transcript(transcript: str) -> str:
    """Apply deterministic, offline cleanup to a raw transcript."""

    text = transcript.replace("\r\n", "\n").replace("\r", "\n").strip()
    if not text:
        return ""

    paragraphs = []
    for paragraph in re.split(r"\n\s*\n", text):
        paragraph = _FILLERS.sub("", paragraph)
        paragraph = _SPACE_BEFORE_PUNCTUATION.sub(r"\1", paragraph)
        paragraph = _MULTIPLE_SPACES.sub(" ", paragraph)
        paragraph = re.sub(r"[ \t]*\n[ \t]*", " ", paragraph).strip()
        if paragraph:
            paragraph = paragraph[0].upper() + paragraph[1:]
            if paragraph[-1] not in ".!?":
                paragraph += "."
            paragraphs.append(paragraph)

    return "\n\n".join(paragraphs)


def copy_to_windows_clipboard(text: str) -> None:
    """Copy text using PowerShell's built-in clipboard command on Windows."""

    if sys.platform != "win32":
        raise RuntimeError("clipboard copy is currently supported on Windows only")
    result = subprocess.run(
        ["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value ([Console]::In.ReadToEnd())"],
        input=text,
        text=True,
        capture_output=True,
        check=False,
    )
    if result.returncode != 0:
        raise RuntimeError("Windows clipboard copy failed")


def _read_input(args: argparse.Namespace) -> str:
    if args.text is not None:
        return args.text
    if args.file is not None:
        return Path(args.file).read_text(encoding="utf-8")
    if sys.stdin.isatty():
        raise SystemExit("Provide --text, --file, or pipe a transcript on stdin.")
    return sys.stdin.read()


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Offline Crabb transcript cleanup prototype")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--text", help="raw transcript text")
    source.add_argument("--file", help="UTF-8 file containing a raw transcript")
    parser.add_argument("--copy", action="store_true", help="copy cleaned text to the Windows clipboard")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    cleaned = clean_transcript(_read_input(args))
    if not cleaned:
        return 0
    print(cleaned)
    if args.copy:
        copy_to_windows_clipboard(cleaned)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
