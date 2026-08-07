#!/usr/bin/env python3
"""Regenerate the oracle values pinned in the `agreement` crate's tests.

The crate implements its own agreement statistics (crates.io has no inter-rater library —
see docs/STACK.md). To avoid grading our own homework, every value asserted in those tests is
cross-checked against an independent implementation:

  * `evalica`  — Krippendorff's alpha, citing Krippendorff (2018) and the 2006 bootstrapping
                 paper. Also handles variable rater counts.
  * `irrCAC`   — Gwet's AC1 and Conger's kappa (which equals Cohen's on two raters).

evalica is a Python package here on purpose: its Rust crate is `crate-type = ["cdylib"]`, so it
cannot be linked from Rust at all. Using it as an out-of-band oracle keeps the `agreement`
crate's only dependency `rand`.

    python3 -m venv .venv && .venv/bin/pip install evalica irrCAC pandas numpy
    .venv/bin/python scripts/validate_agreement.py

Orientation matters: evalica expects **raters as rows, units as columns**. Passing the
transpose silently returns a different, wrong number rather than erroring.
"""

import sys

try:
    import evalica
    import numpy as np
    import pandas as pd
    from irrCAC.raw import CAC
except ImportError:
    sys.exit("needs: pip install evalica irrCAC pandas numpy")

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

# Gwet's AC1 and Cohen's kappa, cross-checked with irrCAC. Two raters, complete data.
# irrCAC's `conger` is Conger's kappa, which coincides with Cohen's for two raters.
CASES_2X2 = {
    "classic_2x2 (20/5/10/15)": ([[0, 0]] * 20 + [[0, 1]] * 5 + [[1, 0]] * 10 + [[1, 1]] * 15,
                                 {"gwet": 0.405940594, "conger": 0.400000000}),
    "paradox_90_5_5_0": ([[0, 0]] * 90 + [[0, 1]] * 5 + [[1, 0]] * 5,
                         {"gwet": 0.889502762, "conger": -0.052631579}),
}

failures = 0

print("Krippendorff's alpha — oracle: evalica")
for name, (rows, pinned) in CASES.items():
    # .T because evalica wants raters as rows.
    got = evalica.alpha(pd.DataFrame(rows, dtype=float).T).alpha
    ok = abs(got - pinned) < 1e-9
    failures += not ok
    print(f"  {'OK ' if ok else 'BAD'}  {name:26} evalica={got:.9f}  pinned={pinned:.9f}")

print("\nGwet's AC1 and Cohen's kappa — oracle: irrCAC")
for name, (rows, pinned) in CASES_2X2.items():
    cac = CAC(pd.DataFrame(rows, columns=["r1", "r2"]))
    for coeff, label in (("gwet", "AC1"), ("conger", "Cohen")):
        got = cac.__getattribute__(coeff)()["est"]["coefficient_value"]
        # irrCAC rounds its reported coefficient, so compare at its precision.
        ok = abs(got - pinned[coeff]) < 1e-4
        failures += not ok
        print(f"  {'OK ' if ok else 'BAD'}  {name:26} {label:<6} irrCAC={got:<12} pinned={pinned[coeff]:.9f}")

print("\nall oracle values match" if not failures else f"\n{failures} MISMATCH — investigate")
sys.exit(1 if failures else 0)
