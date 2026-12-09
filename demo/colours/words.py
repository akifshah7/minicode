#!/usr/bin/env python3
"""Counts words, to show minicode's colours for Python.

A string in triple quotes runs over lines: # this is not a comment,
and 'this' is not a string of its own.
"""
import re
from dataclasses import dataclass

LIMIT = 0x10
WORD = re.compile(r"[a-z']+\b", re.IGNORECASE)  # raw: \b is no escape


@dataclass(frozen=True)
class Entry:
    word: str
    count: int = 0

    def line(self, width: int = 12) -> str:
        return f"{self.word:<{width}}\t{self.count}\n"


def count(text: str) -> list[Entry]:
    seen: dict[str, int] = {}
    for word in WORD.findall(text.lower()):
        seen[word] = seen.get(word, 0) + 1
    ordered = sorted(seen.items(), key=lambda item: (-item[1], item[0]))
    return [Entry(word, n) for word, n in ordered[:LIMIT]]


def describe(entry):
    match entry.count:
        case 1:
            return 'once'
        case n if n > 1e3:
            return "often"
    return None


if __name__ == "__main__":
    sample = 'It\'s the cat\'s hat, \
and the cat is not here'
    print("".join(e.line() for e in count(sample)), end="")
