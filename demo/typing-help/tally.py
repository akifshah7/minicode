"""Tallies words, to show minicode's typing help in Python."""

SKIP = ["}", ")"]  # brackets as words do not count, nor in here: ]


def tally(text):
    seen = {}
    for word in text.split():
        if word not in SKIP:
            seen[word] = seen.get(word, 0) + 1
    return seen




report(tally("the cat ) and the hat }"))
