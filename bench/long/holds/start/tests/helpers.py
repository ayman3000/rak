"""Shared fixtures for the tests."""
from datetime import date

from library.models import Book, Library, Member

DAY = date(2026, 3, 1)


def sample_library() -> Library:
    """Three books and two members, nothing on loan."""
    library = Library()
    library.add_book(Book("B1", "Dune", "Frank Herbert"))
    library.add_book(Book("B2", "Emma", "Jane Austen"))
    library.add_book(Book("B3", "Ulysses", "James Joyce"))
    library.add_member(Member("M1", "Ana Lima"))
    library.add_member(Member("M2", "Ben Okafor"))
    return library
