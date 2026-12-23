; SPDX-License-Identifier: AGPL-3.0-or-later
; Copyright (C) 2026 Furkan Köykıran
;
; WARNING: sat is not a proof. This script asks for an integer strictly between
; 3 and 5. fmath runs a bounded second pass with (get-model) and returns the
; binding for x as a structured counterexample/witness.
(set-logic QF_LIA)
(declare-const x Int)
(assert (and (> x 3) (< x 5)))
(check-sat)
