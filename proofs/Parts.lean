set_option autoImplicit false

namespace Parts

def perPart (chunkLen largest : Nat) : Nat := min (max 1 (largest / max chunkLen 1)) 4294967295

def count (t p : Nat) : Nat := max 1 ((t + p - 1) / p)

def first (t p k : Nat) : Nat := min (k * p) t

def stop (t p k : Nat) : Nat := min (k * p + p) t

def partOf (t p c : Nat) : Nat := min (c / p) (count t p - 1)

def kept (t p : Nat) : Nat → Nat
  | 0 => 0
  | n + 1 => kept t p n + (stop t p n - first t p n)

theorem perPart_pos (chunkLen largest : Nat) : 0 < perPart chunkLen largest := by
  unfold perPart
  omega

theorem chunk_div_le (t p c : Nat) (hp : 0 < p) (hc : c < t) : c / p ≤ count t p - 1 := by
  unfold count
  have h1 : c / p ≤ (t - 1) / p := Nat.div_le_div_right (by omega)
  have h2 : (t + p - 1) / p = (t - 1) / p + 1 := by
    have : t + p - 1 = (t - 1) + 1 * p := by omega
    rw [this, Nat.add_mul_div_right _ _ hp]
  omega

theorem every_chunk_is_in_its_part (t p c : Nat) (hp : 0 < p) (hc : c < t) :
    first t p (partOf t p c) ≤ c ∧ c < stop t p (partOf t p c) := by
  have hle := chunk_div_le t p c hp hc
  have hof : partOf t p c = c / p := by unfold partOf; omega
  rw [hof]
  unfold first stop
  have h1 := Nat.div_mul_le_self c p
  have h2 := Nat.lt_div_mul_add (a := c) hp
  omega

theorem only_one_part_holds_a_chunk (t p c k : Nat) (hc : c < t) (hk : k < count t p)
    (hlo : first t p k ≤ c) (hhi : c < stop t p k) : partOf t p c = k := by
  unfold first at hlo
  unfold stop at hhi
  have hdiv : c / p = k := by
    apply Nat.div_eq_of_lt_le
    · omega
    · rw [Nat.succ_mul]; omega
  unfold partOf
  omega

theorem parts_meet (t p k : Nat) : stop t p k = first t p (k + 1) := by
  unfold stop first
  rw [Nat.succ_mul]

theorem parts_start_at_zero (t p : Nat) : first t p 0 = 0 := by
  unfold first
  simp

theorem kept_is_first (t p n : Nat) : kept t p n = first t p n := by
  induction n with
  | zero => simp [kept, first]
  | succ n ih =>
    simp only [kept, ih]
    unfold first stop
    rw [Nat.succ_mul]
    omega

theorem count_covers (t p : Nat) (hp : 0 < p) : t ≤ count t p * p := by
  unfold count
  have h := Nat.lt_div_mul_add (a := t + p - 1) hp
  have : (t + p - 1) / p ≤ max 1 ((t + p - 1) / p) := Nat.le_max_right _ _
  have : (t + p - 1) / p * p ≤ max 1 ((t + p - 1) / p) * p := Nat.mul_le_mul_right _ this
  omega

theorem the_last_part_ends_at_the_total (t p : Nat) (hp : 0 < p) :
    stop t p (count t p - 1) = t := by
  have hc := count_covers t p hp
  have hpos : 1 ≤ count t p := by unfold count; omega
  unfold stop
  have : (count t p - 1) * p + p = count t p * p := by
    rw [← Nat.succ_mul]; congr 1; omega
  omega

theorem the_confirmations_add_up_to_the_total (t p : Nat) (hp : 0 < p) :
    kept t p (count t p) = t := by
  rw [kept_is_first]
  have := count_covers t p hp
  unfold first
  omega

end Parts
