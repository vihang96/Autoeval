#!/usr/bin/env python3
"""Regenerate the oracle values pinned in the `agreement` crate's tests.

The crate implements its own agreement statistics (crates.io has no inter-rater library —
see docs/STACK.md). To avoid grading our own homework, the values asserted in those tests are
cross-checked against `evalica`, an independent Krippendorff implementation citing
Krippendorff (2018) and the 2006 bootstrapping paper.

evalica is a Python package here on purpose: its Rust crate is `crate-type = ["cdylib"]`, so it
cannot be linked from Rust at all. Using it as an out-of-band oracle keeps the `agreement`
crate's only dependency `rand`.

    python3 -m venv .venv && .venv/bin/pip install evalica pandas numpy
    .venv/bin/python scripts/validate_agreement.py

Orientation matters: evalica expects **raters as rows, units as columns**. Passing the
transpose silently returns a different, wrong number rather than erroring.
"""

import sys

try:
    import evalica
    import numpy as np
    import pandas as pd
except ImportError:
    sys.exit("needs: pip install evalica pandas numpy")

# Each case mirrors a fixture in crates/agreement/src/lib.rs. Rows are units, cols are raters;
# np.nan means "this rater did not rate this unit".
CASES = {
    "classic_2x2 (20/5/10/15)": (
        [[0, 0]] * 20 + [[0, 1]] * 5 + [[1, 0]] * 10 + [[1, 1]] * 15,
        0.400000000,
    ),
    "paradox_90_5_5_0": (
        [[0, 0]] * 90 + [[0, 1]] * 5 + [[1, 0]] * 5,
        -0.047368421,
    ),
    "variable rater counts": (
        [
            [0, 0, np.nan],
            [0, 0, 0],
            [1, np.nan, np.nan],  # single rating: unpairable, excluded
            [1, 1, np.nan],
            [0, 1, 0],
        ],
        0.571428571,
    ),
}

failures = 0
for name, (rows, pinned) in CASES.items():
    # .T because evalica wants raters as rows.
    got = evalica.alpha(pd.DataFrame(rows, dtype=float).T).alpha
    ok = abs(got - pinned) < 1e-9
    failures += not ok
    print(f"  {'OK ' if ok else 'BAD'}  {name:26} evalica={got:.9f}  pinned={pinned:.9f}")

print("\nall oracle values match" if not failures else f"\n{failures} MISMATCH — investigate")
sys.exit(1 if failures else 0)
