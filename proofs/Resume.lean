set_option autoImplicit false

namespace Resume

def total (len c : Nat) : Nat := (len + c - 1) / c

def offset (len c k : Nat) : Nat := min (k * c) len

def whole (len c b : Nat) : Nat := if len ≤ b then total len c else b / c

theorem total_covers (len c : Nat) (hc : 0 < c) : len ≤ total len c * c := by
  unfold total
  have h := Nat.lt_div_mul_add (a := len + c - 1) hc
  omega

theorem total_is_least (len c k : Nat) (hc : 0 < c) (h : len ≤ k * c) : total len c ≤ k := by
  unfold total
  have : (len + c - 1) / c < k + 1 := by
    rw [Nat.div_lt_iff_lt_mul hc, Nat.add_mul, Nat.one_mul]
    omega
  omega

theorem offset_total (len c : Nat) (hc : 0 < c) : offset len c (total len c) = len := by
  unfold offset
  have := total_covers len c hc
  omega

theorem whole_le_total (len c b : Nat) (hc : 0 < c) : whole len c b ≤ total len c := by
  unfold whole
  split
  · exact Nat.le_refl _
  · rename_i h
    unfold total
    exact Nat.div_le_div_right (by omega)

theorem resume_round_trip (len c k : Nat) (hc : 0 < c) (hk : k ≤ total len c) :
    whole len c (offset len c k) = k := by
  unfold offset
  by_cases h : len ≤ k * c
  · have hmin : min (k * c) len = len := Nat.min_eq_right h
    rw [hmin]
    unfold whole
    have := total_is_least len c k hc h
    split
    · omega
    · omega
  · have hmin : min (k * c) len = k * c := Nat.min_eq_left (Nat.le_of_lt (Nat.lt_of_not_le h))
    rw [hmin]
    unfold whole
    split
    · omega
    · exact Nat.mul_div_cancel k hc

theorem served_is_on_disk (len c b : Nat) : offset len c (whole len c b) ≤ b := by
  unfold whole offset
  split
  · rename_i h
    exact Nat.le_trans (Nat.min_le_right _ _) h
  · exact Nat.le_trans (Nat.min_le_left _ _) (Nat.div_mul_le_self b c)

theorem no_whole_chunk_is_missed (len c k b : Nat) (hc : 0 < c) (hk : k ≤ total len c)
    (h : offset len c k ≤ b) : k ≤ whole len c b := by
  unfold whole
  split
  · exact hk
  · rename_i hb
    unfold offset at h
    apply (Nat.le_div_iff_mul_le hc).mpr
    have : ¬ (min (k * c) len = len ∧ len ≤ b) := fun ⟨_, x⟩ => hb x
    omega

theorem kept_iff (len c k b : Nat) (hc : 0 < c) (hk : k ≤ total len c) :
    offset len c k ≤ b ↔ k ≤ whole len c b :=
  ⟨no_whole_chunk_is_missed len c k b hc hk, fun h =>
    Nat.le_trans (by
      unfold offset
      by_cases hl : len ≤ k * c
      · rw [Nat.min_eq_right hl]
        have := served_is_on_disk len c b
        unfold offset at this
        have hw := whole_le_total len c b hc
        have ht := total_is_least len c k hc hl
        have hkw : whole len c b = total len c := by omega
        rw [hkw] at this
        have := offset_total len c hc
        unfold offset at this
        omega
      · rw [Nat.min_eq_left (Nat.le_of_lt (Nat.lt_of_not_le hl))]
        have := served_is_on_disk len c b
        unfold offset at this
        have hm : k * c ≤ whole len c b * c := Nat.mul_le_mul_right c h
        omega) (Nat.le_refl b)⟩

theorem whole_mono (len c a b : Nat) (hc : 0 < c) (h : a ≤ b) : whole len c a ≤ whole len c b := by
  have hw := whole_le_total len c a hc
  apply no_whole_chunk_is_missed len c _ b hc hw
  exact Nat.le_trans (served_is_on_disk len c a) h

end Resume
