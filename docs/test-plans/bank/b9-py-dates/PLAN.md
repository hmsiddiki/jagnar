# Date labels

A small Python 3 module (standard library only) that turns dates into labels for a booking page. Tests use
`python3 -m unittest`.

## Steps

- [ ] **1. Labels**
  - `dates.py`: `label(d)` for a `datetime.date` gives the ISO form `2026-12-10`; `label_range(a, b)` gives
    `2026-12-10 to 2026-12-14`, and a range whose end is before its start raises ValueError.
  - The tests already in `tests/test_dates.py` must pass; add at least 2 more for `label_range`.
  - Done when: `python3 -m unittest discover -s tests` passes

- [ ] **2. Week view**
  - `week(d)`: the 7 labels of the week (Monday first) that holds `d`, in the same form as `label`.
  - Tests for a week that crosses a month and a year end.
  - Done when: `python3 -m unittest discover -s tests` passes
  - Needs: 1
