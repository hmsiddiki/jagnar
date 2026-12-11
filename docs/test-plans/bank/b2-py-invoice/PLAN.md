# Invoice totals

A small Python 3 script (standard library only) that reads invoice lines from a CSV file. The project has no test
runner: each step is checked by running the script.

## Steps

- [ ] **1. Totals**
  - Add `invoice.py`: `python3 invoice.py <file.csv>` reads the columns item, qty, price (the file `sample.csv` is
    there already) and prints one line per item with its line total, then `Total: <sum>` with two decimals.
  - Done when: `python3 invoice.py sample.csv` prints a last line that starts with `Total:` and ends with `42.50`

- [ ] **2. Currency**
  - Ask the owner which currency sign the totals use, and whether it goes before or after the number.
  - Print every amount with that sign, in the owner's chosen place.
  - Done when: `python3 invoice.py sample.csv` prints the total with the owner's sign

- [ ] **3. HTML report**
  - `python3 invoice.py sample.csv --html report.html` also writes a simple HTML page with a table of the lines and
    the total (same sign as step 2).
  - Done when: `report.html` exists after that command and holds the total
  - Needs: 2
