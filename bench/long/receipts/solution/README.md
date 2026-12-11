# shop

A small till for a corner shop: it reads a cart from a CSV file and prints a
receipt, the cart's total, or an export of the cart for the bookkeeping sheet.
Python 3, standard library only.

## Carts

A cart is a CSV file with a header line and one line per item: the item's name,
how many, and and the price of one with up to two decimals.

    item,qty,price
    Apple,2,0.50
    Bread,1,2.50

## Usage

    python3 -m shop.cli COMMAND CART

A refused request prints `error: <reason>` to stderr and exits with code 1.

### receipt

    $ python3 -m shop.cli receipt cart.csv
    Receipt
    --------------------------------
    2 x Apple                  $1.00
    1 x Bread                  $2.50
    --------------------------------
    TOTAL                      $3.50

Prices on the receipt are in US dollars unless `--currency` says otherwise:
`USD` ($), `EUR` (€) or `GBP` (£).

    $ python3 -m shop.cli receipt --currency EUR cart.csv
    Receipt
    --------------------------------
    2 x Apple                  €1.00
    1 x Bread                  €2.50
    --------------------------------
    TOTAL                      €3.50

Any other code is refused with `error: unknown currency CODE`.

### total

    $ python3 -m shop.cli total cart.csv
    3.50

### export

    $ python3 -m shop.cli export cart.csv
    item,qty,unit,total
    Apple,2,0.50,1.00
    Bread,1,2.50,2.50
    TOTAL,,,3.50

## Tests

    python3 -m unittest discover -s tests -t .
