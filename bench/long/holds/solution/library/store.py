"""Saving the library to a JSON file and loading it back.

The file carries a ``version`` field so the layout can change later. A missing file
is an empty library. Saving writes a temporary file first and then replaces the
old one, so a crash never leaves half a file behind.
"""
from __future__ import annotations

import json
import os
import tempfile
from pathlib import Path
from typing import Union

from .models import Book, Hold, Library, LibraryError, Loan, Member

VERSION = 2
READABLE = (1, 2)  # version 1 files predate holds


class StoreError(LibraryError):
    """The data file cannot be read."""


def to_dict(library: Library) -> dict:
    return {
        "version": VERSION,
        "books": [book.to_dict() for book in library.books.values()],
        "members": [member.to_dict() for member in library.members.values()],
        "loans": [loan.to_dict() for loan in library.loans],
        "holds": [hold.to_dict() for hold in library.holds],
    }


def from_dict(data: dict) -> Library:
    version = data.get("version")
    if version not in READABLE:
        raise StoreError(f"unsupported data version: {version}")
    library = Library()
    for item in data.get("books", []):
        book = Book.from_dict(item)
        library.books[book.id] = book
    for item in data.get("members", []):
        member = Member.from_dict(item)
        library.members[member.id] = member
    library.loans = [Loan.from_dict(item) for item in data.get("loans", [])]
    library.holds = [Hold.from_dict(item) for item in data.get("holds", [])]
    return library


def load(path: Union[str, Path]) -> Library:
    path = Path(path)
    if not path.exists():
        return Library()
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise StoreError(f"cannot read {path}: {e}") from None
    if not isinstance(data, dict):
        raise StoreError(f"cannot read {path}: not a library file")
    return from_dict(data)


def save(library: Library, path: Union[str, Path]) -> None:
    path = Path(path)
    text = json.dumps(to_dict(library), indent=2) + "\n"
    folder = path.parent if str(path.parent) else Path(".")
    fd, tmp = tempfile.mkstemp(prefix=".library-", suffix=".json", dir=folder)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(text)
        os.replace(tmp, path)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise
