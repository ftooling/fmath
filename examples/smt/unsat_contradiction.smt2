; SPDX-License-Identifier: AGPL-3.0-or-later
; Copyright (C) 2026 Furkan Köykıran
;
; To prove a goal with Z3, assert its negation and expect unsat.
; This script asserts an explicit contradiction: x > 0 and x < 0.
(set-logic QF_LIA)
(declare-const x Int)
(assert (and (> x 0) (< x 0)))
(check-sat)
