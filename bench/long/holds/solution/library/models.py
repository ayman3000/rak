"""Plain data types for the library: books, members, loans, and the library that keeps them."""
from __future__ import annotations

from dataclasses import dataclass, field
from datetime import date
from decimal import Decimal
from typing import Dict, List, Optional


class LibraryError(Exception):
    """A request the library cannot carry out. The message is shown to the user as is."""


@dataclass
class Book:
    id: str
    title: str
    author: str

    def to_dict(self) -> dict:
        return {"id": self.id, "title": self.title, "author": self.author}

    @classmethod
    def from_dict(cls, data: dict) -> "Book":
        return cls(data["id"], data["title"], data["author"])


@dataclass
class Member:
    id: str
    name: str

    def to_dict(self) -> dict:
        return {"id": self.id, "name": self.name}

    @classmethod
    def from_dict(cls, data: dict) -> "Member":
        return cls(data["id"], data["name"])


@dataclass
class Loan:
    """One checkout of one book. ``returned`` is None while the book is still out."""

    book_id: str
    member_id: str
    checked_out: date
    due: date
    returned: Optional[date] = None
    fee: Decimal = Decimal("0.00")

    @property
    def active(self) -> bool:
        return self.returned is None

    def is_overdue(self, today: date) -> bool:
        return self.active and today > self.due

    def to_dict(self) -> dict:
        return {
            "book_id": self.book_id,
            "member_id": self.member_id,
            "checked_out": self.checked_out.isoformat(),
            "due": self.due.isoformat(),
            "returned": self.returned.isoformat() if self.returned else None,
            "fee": str(self.fee),
        }

    @classmethod
    def from_dict(cls, data: dict) -> "Loan":
        returned = data.get("returned")
        return cls(
            book_id=data["book_id"],
            member_id=data["member_id"],
            checked_out=date.fromisoformat(data["checked_out"]),
            due=date.fromisoformat(data["due"]),
            returned=date.fromisoformat(returned) if returned else None,
            fee=Decimal(data.get("fee", "0.00")),
        )


@dataclass
class Hold:
    """A member waiting for a book. ``ready_until`` is set while the book is set aside for them."""

    book_id: str
    member_id: str
    placed: date
    ready_until: Optional[date] = None

    def to_dict(self) -> dict:
        return {
            "book_id": self.book_id,
            "member_id": self.member_id,
            "placed": self.placed.isoformat(),
            "ready_until": self.ready_until.isoformat() if self.ready_until else None,
        }

    @classmethod
    def from_dict(cls, data: dict) -> "Hold":
        ready = data.get("ready_until")
        return cls(
            book_id=data["book_id"],
            member_id=data["member_id"],
            placed=date.fromisoformat(data["placed"]),
            ready_until=date.fromisoformat(ready) if ready else None,
        )


@dataclass
class Library:
    """Everything the app knows. Loans and holds are kept in the order they were made."""

    books: Dict[str, Book] = field(default_factory=dict)
    members: Dict[str, Member] = field(default_factory=dict)
    loans: List[Loan] = field(default_factory=list)
    holds: List[Hold] = field(default_factory=list)

    def book(self, book_id: str) -> Book:
        try:
            return self.books[book_id]
        except KeyError:
            raise LibraryError(f"no such book: {book_id}") from None

    def member(self, member_id: str) -> Member:
        try:
            return self.members[member_id]
        except KeyError:
            raise LibraryError(f"no such member: {member_id}") from None

    def add_book(self, book: Book) -> None:
        if book.id in self.books:
            raise LibraryError(f"book {book.id} already exists")
        self.books[book.id] = book

    def add_member(self, member: Member) -> None:
        if member.id in self.members:
            raise LibraryError(f"member {member.id} already exists")
        self.members[member.id] = member

    def active_loan(self, book_id: str) -> Optional[Loan]:
        """The loan the book is currently out on, if any."""
        for loan in self.loans:
            if loan.book_id == book_id and loan.active:
                return loan
        return None

    def active_loans(self) -> List[Loan]:
        return [loan for loan in self.loans if loan.active]

    def loans_of(self, member_id: str) -> List[Loan]:
        """The member's loans that are still out."""
        return [loan for loan in self.loans if loan.member_id == member_id and loan.active]

    def queue(self, book_id: str) -> List[Hold]:
        """The holds on a book, first placed first."""
        return [hold for hold in self.holds if hold.book_id == book_id]

    def hold_of(self, book_id: str, member_id: str) -> Optional[Hold]:
        for hold in self.holds:
            if hold.book_id == book_id and hold.member_id == member_id:
                return hold
        return None

    def set_aside(self, book_id: str) -> Optional[Hold]:
        """The hold the book is currently set aside for, if any."""
        for hold in self.queue(book_id):
            if hold.ready_until is not None:
                return hold
        return None
