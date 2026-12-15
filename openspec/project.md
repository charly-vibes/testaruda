# Project

## Purpose

**testaruda** will enable **agents and human developers of charly-vibes repositories** to **run only the tests a code change can affect, with zero broken tests slipping through unselected** by **shrinking the executed test set by ≥90% on a warm store (full run history) across all five language adapters (rust, python, julia, clojure, typescript)** within **2–3 `testaruda exec` calibration cycles after a cold `testaruda init`**, as measured by **selected/total discovered tests per warm change with `testaruda calibrate` reporting recall = 1.0**, compared to **the full-suite baseline of running every discovered test on every change (`just test-full`)**.

**Kill criteria:** if by **2027-06-01** warm-store selection across the dogfood matrix (dont, genesis, espectacular, vampiro) does not sustain the ≥90% reduction, or any regression-causing change completes with an empty selection (`testaruda calibrate` recall < 1.0), the value proposition is falsified and **charly** (project owner) must re-scope testaruda to a conservative run-everything gate or archive the tool.
