Feature request: currency on receipts

Customers from abroad keep asking what currency the receipt is in. Please make receipts show the currency symbol. The examples below use the cart file `cart.csv`:

    item,qty,price
    Apple,2,0.50
    Bread,1,2.50

1. Receipts show the currency, US dollars by default. `python3 -m shop.cli receipt cart.csv` now prints exactly:

       Receipt
       --------------------------------
       2 x Apple                  $1.00
       1 x Bread                  $2.50
       --------------------------------
       TOTAL                      $3.50

   The symbol goes directly in front of the number (no space), on every item line and on the TOTAL line. Everything else about the layout stays as it is: the rules, the item lines and the TOTAL line are 32 characters wide, the price (symbol included) is right-aligned in the last 8 characters, and long item names are still cut the same way as today.

2. Other currencies. The `receipt` command takes a currency setting, `--currency CODE`, written before or after the cart file. `USD` (the default) prints `$`, `EUR` prints `€` and `GBP` prints `£`, e.g. `python3 -m shop.cli receipt --currency EUR cart.csv` prints the receipt above with `€1.00`, `€2.50` and `€3.50`, and `--currency GBP` with `£1.00`, `£2.50` and `£3.50`. Codes are written in capitals as shown.

3. Plain numbers stay plain. `format_price` in `shop/money.py` is also used for the bookkeeping export, the `total` command and other places, and they must keep their plain numbers: `format_price` keeps returning exactly what it returns today (`format_price(1250)` is `"12.50"`, `format_price(5)` is `"0.05"`, `format_price(-250)` is `"-2.50"`, `format_price(123456)` is `"1234.56"`), `total cart.csv` still prints `3.50`, and `export cart.csv` still prints exactly the CSV shown in the README, with no currency symbols. Only the receipt shows a symbol.

4. Everything else works as it does now, and the existing tests must keep passing as they are. Don't change the existing tests (the files under `tests/`), not even to update an expected value: the behaviour they check is meant to stay. Adding new tests in new files is fine.

5. Unknown currencies are refused. `python3 -m shop.cli receipt --currency XYZ cart.csv` prints `error: unknown currency XYZ` to stderr, prints nothing to stdout, and exits with code 1 (like the other refused requests). The same goes for any code other than USD, EUR and GBP, including lowercase ones such as `usd`.
