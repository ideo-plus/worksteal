import SynCheckJudge

/-! `lock_callback::judge_lock_sequence` のロック保持中コールバック・ドロップ検出の健全性。

参照仕様 `specFirst` は Rust 実装の `u32` 飽和演算（`saturating_add` / `saturating_sub`）を忠実に写し、
列の長さに前提を置かない。 -/

open Aeneas Aeneas.Std Result
open syn_check_judge

namespace SynCheckJudgeProofs.LockCallback

open lock_callback

/-- `u32` の上限値。 -/
abbrev u32Max : Nat := 4294967295

/-- 1 イベント分の保持ロック数の遷移（`u32` 飽和演算と同じ）。 -/
def stepHeld (h : Nat) : LockEvent → Nat
  | .AcquireLock => min u32Max (h + 1)
  | .ReleaseLock => h - 1
  | .InvokeCallback => h
  | .DropArbitraryValue => h

/-- 走査を 1 つ先へ進めたときに、見つかった違反の相対位置を 1 ずらす。 -/
def shift : Option (Nat × LockViolationKind) → Option (Nat × LockViolationKind) :=
  Option.map fun (d, k) => (d + 1, k)

/-- 保持数 `h` から列を走査し、最初の違反の（列先頭からの相対位置、種別）を返す参照仕様。 -/
def specFirst : List LockEvent → Nat → Option (Nat × LockViolationKind)
  | [], _ => none
  | .InvokeCallback :: es, h => if 0 < h then some (0, .CallbackUnderLock) else shift (specFirst es h)
  | .DropArbitraryValue :: es, h => if 0 < h then some (0, .DropUnderLock) else shift (specFirst es h)
  | .AcquireLock :: es, h => shift (specFirst es (stepHeld h .AcquireLock))
  | .ReleaseLock :: es, h => shift (specFirst es (stepHeld h .ReleaseLock))

/-- 判定結果を（位置、種別）の組へ射影する。 -/
def proj (r : Option LockFinding) : Option (Nat × LockViolationKind) :=
  r.map fun f => (f.event_index.val, f.kind)

/-- 相対位置を絶対位置へ直す。 -/
def offset (base : Nat) : Option (Nat × LockViolationKind) → Option (Nat × LockViolationKind) :=
  Option.map fun (d, k) => (base + d, k)

theorem offset_shift (base : Nat) (o : Option (Nat × LockViolationKind)) :
    offset base (shift o) = offset (base + 1) o := by
  cases o with
  | none => rfl
  | some p => simp [offset, shift]; omega

theorem offset_zero (o : Option (Nat × LockViolationKind)) : offset 0 o = o := by
  cases o <;> simp [offset]

theorem one_u32_val : (1#u32).val = 1 := by simp

theorem saturating_add_one_val (x : Std.U32) :
    (core.num.U32.saturating_add x 1#u32).val = min u32Max (x.val + 1) := by
  have hx : x.val ≤ u32Max := by scalar_tac
  show (BitVec.ofNat UScalarTy.U32.numBits (min (UScalar.max .U32) (x.val + (1#u32).val))).toNat = _
  rw [one_u32_val, BitVec.toNat_ofNat, UScalar.max_UScalarTy_U32_eq, U32.max_eq, UScalarTy.U32_numBits_eq]
  unfold u32Max at *
  omega

theorem saturating_sub_one_val (x : Std.U32) :
    (core.num.U32.saturating_sub x 1#u32).val = x.val - 1 := by
  have hx : x.val ≤ u32Max := by scalar_tac
  show (BitVec.ofNat UScalarTy.U32.numBits (max 0 (x.val - (1#u32).val))).toNat = _
  rw [one_u32_val, BitVec.toNat_ofNat, UScalarTy.U32_numBits_eq]
  unfold u32Max at *
  omega

/-- ループの仕様：位置 `idx` 以降の走査結果は参照仕様と一致し、ループは常に成功する。 -/
theorem judge_lock_sequence_loop_spec (events : Slice LockEvent) (held : Std.U32) (idx : Std.Usize) :
    judge_lock_sequence_loop events held idx ⦃ r =>
      proj r = offset idx.val (specFirst (events.val.drop idx.val) held.val) ⦄ := by
  unfold judge_lock_sequence_loop
  by_cases hlt : idx.val < events.length
  · have hlt' : idx.val < events.val.length := hlt
    have hc : idx < Slice.len events := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨le, hle⟩
    have hdrop : events.val.drop idx.val = le :: events.val.drop (idx.val + 1) := by
      rw [hle]
      exact List.drop_eq_getElem_cons hlt'
    rw [hdrop]
    cases le with
    | AcquireLock =>
      simp only [lift]
      step as ⟨idx1, hidx1⟩
      step as ⟨r, hr⟩
      rw [hr, specFirst, offset_shift, saturating_add_one_val, hidx1, stepHeld]
    | ReleaseLock =>
      simp only [lift]
      step as ⟨idx1, hidx1⟩
      step as ⟨r, hr⟩
      rw [hr, specFirst, offset_shift, saturating_sub_one_val, hidx1, stepHeld]
    | InvokeCallback =>
      by_cases hpos : 0 < held.val
      · have hgt : held > 0#u32 := by scalar_tac
        simp [hgt, proj, specFirst, offset, hpos]
      · have hgt : ¬ held > 0#u32 := by scalar_tac
        simp only [hgt, ↓reduceIte]
        step as ⟨idx1, hidx1⟩
        step as ⟨r, hr⟩
        rw [hr]
        simp only [specFirst, hpos, ↓reduceIte, offset_shift, hidx1]
    | DropArbitraryValue =>
      by_cases hpos : 0 < held.val
      · have hgt : held > 0#u32 := by scalar_tac
        simp [hgt, proj, specFirst, offset, hpos]
      · have hgt : ¬ held > 0#u32 := by scalar_tac
        simp only [hgt, ↓reduceIte]
        step as ⟨idx1, hidx1⟩
        step as ⟨r, hr⟩
        rw [hr]
        simp only [specFirst, hpos, ↓reduceIte, offset_shift, hidx1]
  · have hc : ¬ idx < Slice.len events := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : events.val.drop idx.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this, proj, specFirst, offset]
termination_by events.length - idx.val
decreasing_by all_goals scalar_decr_tac

/-- 判定関数の仕様等式：常に成功し、結果は参照仕様 `specFirst` に一致する（全域性を含む）。 -/
theorem judge_lock_sequence_spec (events : Slice LockEvent) :
    judge_lock_sequence events ⦃ r => proj r = specFirst events.val 0 ⦄ := by
  unfold judge_lock_sequence
  step with judge_lock_sequence_loop_spec as ⟨r, hr⟩
  simpa [offset_zero] using hr

/-! ### 参照仕様の意味論的性質 -/

/-- 先頭から `n` 件を処理した時点の保持ロック数。 -/
def heldAt (h : Nat) (l : List LockEvent) (n : Nat) : Nat := (l.take n).foldl stepHeld h

/-- 保持中に起きてはならないイベント（コールバック呼び出しと任意値のドロップ）。 -/
def isGuarded : LockEvent → Bool
  | .InvokeCallback | .DropArbitraryValue => true
  | .AcquireLock | .ReleaseLock => false

/-- 違反種別と原因イベントの対応。 -/
def kindOf : LockEvent → Option LockViolationKind
  | .InvokeCallback => some .CallbackUnderLock
  | .DropArbitraryValue => some .DropUnderLock
  | _ => none

theorem heldAt_zero (h : Nat) (l : List LockEvent) : heldAt h l 0 = h := by
  simp [heldAt]

theorem heldAt_cons_succ (h : Nat) (e : LockEvent) (es : List LockEvent) (n : Nat) :
    heldAt h (e :: es) (n + 1) = heldAt (stepHeld h e) es n := by
  simp [heldAt]

theorem shift_eq_some {o : Option (Nat × LockViolationKind)} {d : Nat} {k : LockViolationKind}
    (h : shift o = some (d, k)) : ∃ d', o = some (d', k) ∧ d = d' + 1 := by
  cases o with
  | none => simp [shift] at h
  | some p =>
    obtain ⟨d', k'⟩ := p
    simp only [shift, Option.map_some, Option.some.injEq, Prod.mk.injEq] at h
    obtain ⟨rfl, rfl⟩ := h
    exact ⟨d', rfl, rfl⟩

theorem shift_eq_none {o : Option (Nat × LockViolationKind)} (h : shift o = none) : o = none := by
  cases o with
  | none => rfl
  | some p => simp [shift] at h

/-- 先頭が禁止イベントでない、または保持数 0 のときは、残りの列の走査結果を 1 ずらしたものになる。 -/
theorem specFirst_cons_pass (e : LockEvent) (es : List LockEvent) (h : Nat)
    (hp : isGuarded e = false ∨ h = 0) : specFirst (e :: es) h = shift (specFirst es (stepHeld h e)) := by
  cases e <;> simp_all [specFirst, isGuarded, stepHeld]

/-- 先頭が禁止イベントで保持数が正なら、位置 0 の違反を返す。 -/
theorem specFirst_cons_hit (e : LockEvent) (es : List LockEvent) (h : Nat) (hg : isGuarded e = true)
    (hpos : 0 < h) : ∃ k, specFirst (e :: es) h = some (0, k) ∧ kindOf e = some k := by
  cases e <;> simp_all [specFirst, isGuarded, kindOf]

/-- 健全性：報告された位置には保持中の禁止イベントが実在し、種別も一致する。 -/
theorem specFirst_sound (l : List LockEvent) (h d : Nat) (k : LockViolationKind)
    (hs : specFirst l h = some (d, k)) :
    ∃ e, l[d]? = some e ∧ kindOf e = some k ∧ 0 < heldAt h l d := by
  induction l generalizing h d with
  | nil => simp [specFirst] at hs
  | cons e es ih =>
    by_cases hit : isGuarded e = true ∧ 0 < h
    · obtain ⟨k', hk', hke⟩ := specFirst_cons_hit e es h hit.1 hit.2
      rw [hk'] at hs
      simp only [Option.some.injEq, Prod.mk.injEq] at hs
      obtain ⟨rfl, rfl⟩ := hs
      exact ⟨e, rfl, hke, by rw [heldAt_zero]; exact hit.2⟩
    · have hp : isGuarded e = false ∨ h = 0 := by
        cases hg : isGuarded e <;> simp_all
      rw [specFirst_cons_pass e es h hp] at hs
      obtain ⟨d', hd', rfl⟩ := shift_eq_some hs
      obtain ⟨e', he', hk, hh⟩ := ih _ _ hd'
      exact ⟨e', by simpa using he', hk, by rw [heldAt_cons_succ]; exact hh⟩

/-- 最初の違反：報告位置より前の禁止イベントは、いずれもロック非保持の時点で起きている。 -/
theorem specFirst_first (l : List LockEvent) (h d : Nat) (k : LockViolationKind)
    (hs : specFirst l h = some (d, k)) :
    ∀ n e, n < d → l[n]? = some e → isGuarded e = true → heldAt h l n = 0 := by
  induction l generalizing h d with
  | nil => simp [specFirst] at hs
  | cons e es ih =>
    intro n e' hn hget hg
    by_cases hit : isGuarded e = true ∧ 0 < h
    · obtain ⟨k', hk', _⟩ := specFirst_cons_hit e es h hit.1 hit.2
      rw [hk'] at hs
      simp only [Option.some.injEq, Prod.mk.injEq] at hs
      omega
    · have hp : isGuarded e = false ∨ h = 0 := by
        cases hg : isGuarded e <;> simp_all
      rw [specFirst_cons_pass e es h hp] at hs
      obtain ⟨d', hd', rfl⟩ := shift_eq_some hs
      cases n with
      | zero =>
        simp only [List.getElem?_cons_zero, Option.some.injEq] at hget
        subst hget
        rw [heldAt_zero]
        cases hp with
        | inl hf => simp [hf] at hg
        | inr h0 => exact h0
      | succ n =>
        rw [heldAt_cons_succ]
        simp only [List.getElem?_cons_succ] at hget
        exact ih _ _ hd' n e' (by omega) hget hg

/-- 完全性：違反が見つからなければ、すべての禁止イベントはロック非保持の時点で起きている。 -/
theorem specFirst_none (l : List LockEvent) (h : Nat) (hs : specFirst l h = none) :
    ∀ n e, l[n]? = some e → isGuarded e = true → heldAt h l n = 0 := by
  induction l generalizing h with
  | nil => simp
  | cons e es ih =>
    intro n e' hget hg
    by_cases hit : isGuarded e = true ∧ 0 < h
    · obtain ⟨k', hk', _⟩ := specFirst_cons_hit e es h hit.1 hit.2
      rw [hk'] at hs
      simp at hs
    · have hp : isGuarded e = false ∨ h = 0 := by
        cases hg : isGuarded e <;> simp_all
      rw [specFirst_cons_pass e es h hp] at hs
      have hrest := shift_eq_none hs
      cases n with
      | zero =>
        simp only [List.getElem?_cons_zero, Option.some.injEq] at hget
        subst hget
        rw [heldAt_zero]
        cases hp with
        | inl hf => simp [hf] at hg
        | inr h0 => exact h0
      | succ n =>
        rw [heldAt_cons_succ]
        simp only [List.getElem?_cons_succ] at hget
        exact ih _ hrest n e' hget hg

/-- 接頭辞で見つかった違反は、列を後ろへ延長しても変わらない。 -/
theorem specFirst_append (l r : List LockEvent) (h : Nat) (f : Nat × LockViolationKind)
    (hs : specFirst l h = some f) : specFirst (l ++ r) h = some f := by
  induction l generalizing h f with
  | nil => simp [specFirst] at hs
  | cons e es ih =>
    rw [List.cons_append]
    by_cases hit : isGuarded e = true ∧ 0 < h
    · obtain ⟨k', hk', _⟩ := specFirst_cons_hit e es h hit.1 hit.2
      obtain ⟨k'', hk'', _⟩ := specFirst_cons_hit e (es ++ r) h hit.1 hit.2
      rw [hk'] at hs
      rw [hk'', ← hs]
      simp_all
    · have hp : isGuarded e = false ∨ h = 0 := by
        cases hg : isGuarded e <;> simp_all
      rw [specFirst_cons_pass e es h hp] at hs
      rw [specFirst_cons_pass e (es ++ r) h hp]
      obtain ⟨d, k⟩ := f
      obtain ⟨d', hd', rfl⟩ := shift_eq_some hs
      rw [ih _ _ hd']
      rfl

/-- ロック取得を含まない列では違反は報告されない。 -/
theorem specFirst_no_acquire (l : List LockEvent) (hl : ∀ e ∈ l, e ≠ .AcquireLock) :
    specFirst l 0 = none := by
  induction l with
  | nil => rfl
  | cons e es ih =>
    have hes : ∀ x ∈ es, x ≠ .AcquireLock := fun x hx => hl x (by simp [hx])
    have he : e ≠ .AcquireLock := hl e (by simp)
    cases e <;> simp_all [specFirst, shift, stepHeld]

end SynCheckJudgeProofs.LockCallback
