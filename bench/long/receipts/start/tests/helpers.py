import os
import tempfile

CART = "item,qty,price\nApple,2,0.50\nBread,1,2.50\n"


def write_cart(test, text=CART):
    """Writes a cart file that is removed after the test; returns its path."""
    fd, path = tempfile.mkstemp(suffix=".csv")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)
    test.addCleanup(os.remove, path)
    return path
