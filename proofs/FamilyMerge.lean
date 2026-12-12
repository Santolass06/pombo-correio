set_option autoImplicit false

structure Body where
  author : Nat
  presence : Bool
  order : Nat
deriving Repr, Inhabited

abbrev Entries := List (Nat × Nat)

def omin : Option Nat → Option Nat → Option Nat
  | none, y => y
  | some a, none => some a
  | some a, some b => some (min a b)

def sigOf : Entries → Nat → Option Nat
  | [], _ => none
  | (j, g) :: rest, i => if j = i then omin (some g) (sigOf rest i) else sigOf rest i

section
variable (body : Nat → Body)

def newer (j i : Nat) : Bool :=
  (body j).presence && (body j).author == (body i).author &&
    ((body j).order > (body i).order || ((body j).order == (body i).order && j > i))

def dominated (s : Entries) (i : Nat) : Bool :=
  s.any (fun p => newer body p.1 i)

def compactList (s : Entries) : Entries :=
  s.filter (fun p => !((body p.1).presence && dominated body s p.1))

def view (s : Entries) (i : Nat) : Option Nat :=
  if (body i).presence && dominated body s i then none else sigOf s i
end

theorem omin_comm (a b : Option Nat) : omin a b = omin b a := by
  cases a <;> cases b <;> simp [omin, Nat.min_comm]

theorem omin_assoc (a b c : Option Nat) : omin (omin a b) c = omin a (omin b c) := by
  cases a <;> cases b <;> cases c <;> simp [omin, Nat.min_assoc]

theorem omin_self (a : Option Nat) : omin a a = a := by
  cases a <;> simp [omin]

theorem sigOf_append (a b : Entries) (i : Nat) : sigOf (a ++ b) i = omin (sigOf a i) (sigOf b i) := by
  induction a with
  | nil => cases h : sigOf b i <;> simp [sigOf, omin, h]
  | cons p rest ih =>
    obtain ⟨j, g⟩ := p
    by_cases h : j = i
    · simp [sigOf, h, ih, omin_assoc]
    · simp [sigOf, h, ih]

theorem sigOf_self_append (a : Entries) (i : Nat) : sigOf (a ++ a) i = sigOf a i := by
  rw [sigOf_append, omin_self]

theorem sigOf_filter (s : Entries) (f : Nat × Nat → Bool) (i : Nat)
    (keeps : ∀ p ∈ s, p.1 = i → f p = true) : sigOf (s.filter f) i = sigOf s i := by
  induction s with
  | nil => rfl
  | cons p rest ih =>
    obtain ⟨j, g⟩ := p
    have rest_keeps : ∀ q ∈ rest, q.1 = i → f q = true := fun q hq => keeps q (List.mem_cons_of_mem _ hq)
    by_cases h : j = i
    · have : f (j, g) = true := keeps (j, g) (List.mem_cons_self) h
      subst h
      simp [List.filter, this, sigOf, ih rest_keeps]
    · by_cases hf : f (j, g) = true
      · simp [List.filter, hf, sigOf, h, ih rest_keeps]
      · simp [List.filter, hf, sigOf, h, ih rest_keeps]

theorem countP_mono {α} (P Q : α → Bool) (L : List α) (imp : ∀ x ∈ L, P x = true → Q x = true) :
    L.countP P ≤ L.countP Q := by
  induction L with
  | nil => simp
  | cons a l ih =>
    have il := ih (fun x hx => imp x (List.mem_cons_of_mem _ hx))
    simp only [List.countP_cons]
    by_cases hp : P a = true
    · have hq := imp a List.mem_cons_self hp
      simp [hp, hq]; omega
    · by_cases hq : Q a = true <;> simp [hp, hq] <;> omega

theorem countP_lt {α} (P Q : α → Bool) (L : List α) (imp : ∀ x ∈ L, P x = true → Q x = true)
    (w : α) (hw : w ∈ L) (hq : Q w = true) (hp : P w = false) : L.countP P < L.countP Q := by
  induction L with
  | nil => simp at hw
  | cons a l ih =>
    have imp' : ∀ x ∈ l, P x = true → Q x = true := fun x hx => imp x (List.mem_cons_of_mem _ hx)
    simp only [List.countP_cons]
    rcases List.mem_cons.mp hw with rfl | hl
    · have := countP_mono P Q l imp'
      simp [hq, hp]; omega
    · have := ih imp' hl
      by_cases hpa : P a = true
      · have hqa := imp a List.mem_cons_self hpa
        simp [hpa, hqa]; omega
      · by_cases hqa : Q a = true <;> simp [hpa, hqa] <;> omega

section
variable (body : Nat → Body)

theorem newer_irrefl (j : Nat) : newer body j j = false := by
  simp [newer]

theorem newer_trans (x y z : Nat) (h1 : newer body x y = true) (h2 : newer body y z = true) :
    newer body x z = true := by
  simp only [newer, Bool.and_eq_true, Bool.or_eq_true, beq_iff_eq, decide_eq_true_eq] at *
  obtain ⟨⟨px, axy⟩, oxy⟩ := h1
  obtain ⟨⟨_, ayz⟩, oyz⟩ := h2
  exact ⟨⟨px, axy.trans ayz⟩, by omega⟩
end

section
variable (body : Nat → Body)

theorem undominated_top (L : Entries) (z : Nat) (hz : ∃ g, (z, g) ∈ L) :
    ∃ y, (∃ g, (y, g) ∈ L) ∧ (y = z ∨ newer body y z = true) ∧ dominated body L y = false := by
  by_cases hd : dominated body L z = true
  · obtain ⟨⟨w, gw⟩, hwL, hwz⟩ := List.any_eq_true.mp hd
    have dec : L.countP (fun p => newer body p.1 w) < L.countP (fun p => newer body p.1 z) :=
      countP_lt _ _ L (fun x _ h => newer_trans body x.1 w z h hwz) (w, gw) hwL hwz (newer_irrefl body w)
    obtain ⟨y, hy, hyw, hyd⟩ := undominated_top L w ⟨gw, hwL⟩
    refine ⟨y, hy, Or.inr ?_, hyd⟩
    rcases hyw with rfl | h
    · exact hwz
    · exact newer_trans body _ _ _ h hwz
  · exact ⟨z, hz, Or.inl rfl, by simpa using hd⟩
termination_by L.countP (fun p => newer body p.1 z)

theorem dominated_append (a b : Entries) (i : Nat) :
    dominated body (a ++ b) i = (dominated body a i || dominated body b i) := by
  simp [dominated, List.any_append]

theorem dominated_compact_le (a b : Entries) (i : Nat) (h : dominated body (compactList body a ++ b) i = true) :
    dominated body (a ++ b) i = true := by
  obtain ⟨p, hp, hn⟩ := List.any_eq_true.mp h
  apply List.any_eq_true.mpr
  refine ⟨p, ?_, hn⟩
  rcases List.mem_append.mp hp with ha | hb
  · exact List.mem_append_left _ (List.mem_filter.mp ha).1
  · exact List.mem_append_right _ hb

theorem view_compact_left (a b : Entries) (i : Nat) :
    view body (compactList body a ++ b) i = view body (a ++ b) i := by
  unfold view
  by_cases hp : (body i).presence = true
  · by_cases hd : dominated body (a ++ b) i = true
    · have hd' : dominated body (compactList body a ++ b) i = true := by
        obtain ⟨⟨z, gz⟩, hzL, hzi⟩ := List.any_eq_true.mp hd
        obtain ⟨y, ⟨gy, hyL⟩, hyz, hyd⟩ := undominated_top body (a ++ b) z ⟨gz, hzL⟩
        have hyi : newer body y i = true := by
          rcases hyz with rfl | h
          · exact hzi
          · exact newer_trans body _ _ _ h hzi
        apply List.any_eq_true.mpr
        refine ⟨(y, gy), ?_, hyi⟩
        rcases List.mem_append.mp hyL with ha | hb
        · apply List.mem_append_left
          have hya : dominated body a y = false := by
            cases h' : dominated body a y
            · rfl
            · rw [dominated_append, h'] at hyd
              simp at hyd
          simp [compactList, List.mem_filter, ha, hya]
        · exact List.mem_append_right _ hb
      simp [hp, hd, hd']
    · have hd' : dominated body (compactList body a ++ b) i = false := by
        cases h' : dominated body (compactList body a ++ b) i
        · rfl
        · exact absurd (dominated_compact_le body a b i h') hd
      have hai : dominated body a i = false := by
        cases h' : dominated body a i
        · rfl
        · rw [dominated_append, h'] at hd
          simp at hd
      have keep : sigOf (compactList body a) i = sigOf a i :=
        sigOf_filter a _ i (fun p _ hpi => by rw [hpi]; simp [hai])
      simp [hd, hd', sigOf_append, keep]
  · have keep : sigOf (compactList body a) i = sigOf a i :=
      sigOf_filter a _ i (fun p _ hpi => by rw [hpi]; simp [hp])
    simp [hp, sigOf_append, keep]

theorem view_compact (s : Entries) (i : Nat) : view body (compactList body s) i = view body s i := by
  simpa using view_compact_left body s [] i

theorem view_swap (a b : Entries) (i : Nat) : view body (a ++ b) i = view body (b ++ a) i := by
  unfold view
  rw [dominated_append, dominated_append, Bool.or_comm, sigOf_append, sigOf_append, omin_comm]

theorem view_compact_right (a b : Entries) (i : Nat) :
    view body (a ++ compactList body b) i = view body (a ++ b) i := by
  rw [view_swap, view_compact_left, view_swap]

def merge (a b : Entries) : Entries := compactList body (a ++ b)

theorem merge_comm (a b : Entries) (i : Nat) : view body (merge body a b) i = view body (merge body b a) i := by
  simp only [merge, view_compact]
  exact view_swap body a b i

theorem merge_assoc (a b c : Entries) (i : Nat) :
    view body (merge body (merge body a b) c) i = view body (merge body a (merge body b c)) i := by
  simp only [merge, view_compact, view_compact_left, view_compact_right, List.append_assoc]

theorem merge_idem (a : Entries) (i : Nat) : view body (merge body a a) i = view body a i := by
  simp only [merge, view_compact]
  unfold view
  rw [dominated_append, Bool.or_self, sigOf_self_append]

theorem compacting_first_changes_nothing (a b : Entries) (i : Nat) :
    view body (merge body (compactList body a) (compactList body b)) i = view body (merge body a b) i := by
  simp only [merge, view_compact, view_compact_left, view_compact_right]

theorem an_act_that_is_not_a_presence_is_never_lost (a b : Entries) (i g : Nat)
    (act : (body i).presence = false) (held : sigOf a i = some g) :
    ∃ h, view body (merge body a b) i = some h ∧ h ≤ g := by
  simp only [merge, view_compact]
  unfold view
  rw [sigOf_append, held]
  cases hb : sigOf b i with
  | none => exact ⟨g, by simp [act, omin], Nat.le_refl g⟩
  | some k => exact ⟨min g k, by simp [act, omin], Nat.min_le_left g k⟩

theorem the_smaller_signature_is_kept (a b : Entries) (i g k : Nat)
    (act : (body i).presence = false) (ha : sigOf a i = some g) (hb : sigOf b i = some k) :
    view body (merge body a b) i = some (min g k) := by
  simp only [merge, view_compact]
  unfold view
  simp [act, sigOf_append, ha, hb, omin]
end
