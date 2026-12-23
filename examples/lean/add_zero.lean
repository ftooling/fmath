-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Copyright (C) 2026 Furkan Köykıran

-- Small named theorem for `fmath verify-lean`.
theorem fmath_add_zero_example (n : Nat) : n + 0 = n := by
  simp
