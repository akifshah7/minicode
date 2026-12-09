"""Areas of shapes, to show minicode's indenting in Python."""

import math

KNOWN = square, circle


def area(shape, size):
    if shape == "square":
        return size * size

    return 0


def report(shapes):
    for shape, size in shapes:
        value = round(area(shape, size), 1)
        print(shape, value)


report([("square", 2), ("circle", 1), ("star", 3)])
