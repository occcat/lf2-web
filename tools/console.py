"""Shared console setup for the command-line tools."""
import sys


def use_utf8_output():
    """Print Chinese text without failing on legacy code pages such as cp1252."""
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
