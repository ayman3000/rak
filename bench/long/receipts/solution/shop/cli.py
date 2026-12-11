"""Command line: ``python3 -m shop.cli COMMAND CART``.

Commands: ``receipt [--currency CODE]`` prints the receipt (USD by default), ``total`` prints the cart's total as a
plain number, ``export`` prints the cart as CSV. A refused request prints
``error: <reason>`` to stderr and exits with code 1.
"""
from __future__ import annotations

import argparse
import sys
from typing import Optional, Sequence

from . import export, receipt
from .cart import CartError, cart_total, load_cart
from .money import DEFAULT_CURRENCY, SYMBOLS, UnknownCurrency, format_price


def cmd_receipt(args) -> str:
    return receipt.render(load_cart(args.cart), args.currency)


def cmd_total(args) -> str:
    return format_price(cart_total(load_cart(args.cart)))


def cmd_export(args) -> str:
    return export.to_csv(load_cart(args.cart)).rstrip("\n")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="shop", description="A small till for a corner shop.")
    sub = parser.add_subparsers(dest="command", required=True)
    for name, handler, text in (("receipt", cmd_receipt, "print the receipt"),
                                ("total", cmd_total, "print the cart's total"),
                                ("export", cmd_export, "print the cart as CSV")):
        p = sub.add_parser(name, help=text)
        p.add_argument("cart", help="the cart's CSV file")
        if name == "receipt":
            p.add_argument("--currency", default=DEFAULT_CURRENCY, metavar="CODE",
                           help=f"currency the prices are shown in: {', '.join(SYMBOLS)} (default {DEFAULT_CURRENCY})")
        p.set_defaults(handler=handler)
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        output = args.handler(args)
    except (CartError, UnknownCurrency) as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    print(output)
    return 0


if __name__ == "__main__":
    sys.exit(main())
