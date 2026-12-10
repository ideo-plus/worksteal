import WorkstealDomainProofs.Spec.VecOps

/-! 部分正当性（成功したときだけ事後条件を主張する）の基盤。

Aeneas の `spec` / `dspec` はどちらも失敗（`fail`）を許さない。`Vec.push` は長さが `Usize.max` に届くと失敗し、
`global_queue` などの長さは `WellFormed` の外にあるため、遷移の保存定理は「`ok` で返ったならば」の形で書く。
成功した結果から中間値を取り出すため、`bind` の成功の逆算 `bind_eq_ok` をここで示す。

`PSpec` という名前のコンビネータは置かず、`bind_eq_ok` と、`= ok` の仮定を剥がすマクロ（`pstep` / `pmut` / `pidx` /
`pfinish` / `pnorm`）で代える。命名規約：`*_spec` は全正当性（`⦃ ⦄`）、`*_ok` は部分正当性（`= ok x` を仮定する）、
`*_nofail` は失敗しないこと（`⦃ _ => True ⦄`）。拒否定理は全正当性で書く（`Spec/Total.lean`）。 -/

open Aeneas Aeneas.Std Result

namespace WorkstealDomainProofs

theorem bind_eq_ok {α β : Type} {m : Result α} {f : α → Result β} {y : β} :
    Std.bind m f = ok y ↔ ∃ x, m = ok x ∧ f x = ok y := by
  constructor
  · cases m with
    | ret r => intro h; exact ⟨r, rfl, by simpa using h⟩
    | vis i k => intro h; simp at h
    | div => intro h; simp at h
  · rintro ⟨x, rfl, h⟩
    simpa using h

/-- `do` 記法（型クラスの `>>=`）版。抽出コードはこちらの形になる。 -/
theorem bind_tc_eq_ok {α β : Type} {m : Result α} {f : α → Result β} {y : β} :
    (do let x ← m; f x) = ok y ↔ ∃ x, m = ok x ∧ f x = ok y :=
  bind_eq_ok

/-- 全正当性の仕様は、成功した結果について事後条件を与える。 -/
theorem spec_of_eq_ok {α : Type} {m : Result α} {P : α → Prop} {x : α} (h : m ⦃ P ⦄) (hx : m = ok x) : P x := by
  rw [hx] at h
  simpa using h

theorem spec_of_eq_ok_pair {α β : Type} {m : Result (α × β)} {P : α → β → Prop} {a : α} {b : β}
    (h : m ⦃ a b => P a b ⦄) (hx : m = ok (a, b)) : P a b := by
  rw [hx] at h
  simpa using h

theorem ok_eq_ok_iff {α : Type} {a b : α} : (ok a : Result α) = ok b ↔ a = b := by simp

theorem uadd_eq_ok {ty : UScalarTy} {x y z : UScalar ty} (h : x + y = ok z) : z.val = x.val + y.val := by
  have := UScalar.add_equiv x y
  rw [h] at this
  simpa using this.2.1

theorem usize_add_one_eq_ok {x z : Usize} (h : x + 1#usize = ok z) : z.val = x.val + 1 := by
  have := uadd_eq_ok h
  simpa using this

theorem usize_sub_one_eq_ok {x z : Usize} (h : x - 1#usize = ok z) : x.val = z.val + 1 := by
  have := UScalar.sub_equiv x 1#usize
  rw [h] at this
  simpa using this.2.1

theorem vec_len_val {α : Type} (v : alloc.vec.Vec α) : (alloc.vec.Vec.len v).val = v.val.length := by
  simp

theorem usub_eq_ok {ty : UScalarTy} {x y z : UScalar ty} (h : x - y = ok z) : x.val = z.val + y.val := by
  have := UScalar.sub_equiv x y
  rw [h] at this
  simpa using this.2.1

theorem vec_set_set {α : Type} (v : alloc.vec.Vec α) (i : Usize) (a b : α) : (v.set i a).set i b = v.set i b := by
  apply alloc.vec.Vec.ext
  simp [alloc.vec.Vec.set_val_eq, List.set_set]

theorem vec_set_getElem_self {α : Type} (v : alloc.vec.Vec α) (i : Usize) (a : α) (h : i.val < (v.set i a).val.length) :
    (v.set i a).val[i.val] = a := by
  simp [alloc.vec.Vec.set_val_eq]

theorem vec_push_eq_ok {α : Type} {v v' : alloc.vec.Vec α} {x : α} (h : alloc.vec.Vec.push v x = ok v') :
    v'.val = v.val ++ [x] := by
  unfold alloc.vec.Vec.push at h
  dsimp only at h
  split at h
  · simp only [ok_eq_ok_iff] at h
    subst h
    simp
  · simp at h

theorem vec_index_eq_ok {α : Type} {v : alloc.vec.Vec α} {i : Usize} {x : α}
    (h : alloc.vec.Vec.index (core.slice.index.SliceIndexUsizeSlice α) v i = ok x) :
    ∃ hi : i.val < v.val.length, x = v.val[i.val] := by
  by_cases hi : i.val < v.val.length
  · refine ⟨hi, ?_⟩
    rw [vec_index_eq v i hi] at h
    simpa using h.symm
  · have : (v.slice.val)[i.val]? = none := List.getElem?_eq_none (Nat.le_of_not_lt hi)
    simp [alloc.vec.Vec.index, Slice.index_usize, this] at h

theorem vec_index_mut_eq_ok {α : Type} {v : alloc.vec.Vec α} {i : Usize} {x : α} {back : α → alloc.vec.Vec α}
    (h : alloc.vec.Vec.index_mut (core.slice.index.SliceIndexUsizeSlice α) v i = ok (x, back)) :
    ∃ hi : i.val < v.val.length, x = v.val[i.val] ∧ back = v.set i := by
  by_cases hi : i.val < v.val.length
  · refine ⟨hi, ?_⟩
    rw [vec_index_mut_eq v i hi] at h
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at h
    exact ⟨h.1.symm, h.2.symm⟩
  · have : (v.slice.val)[i.val]? = none := List.getElem?_eq_none (Nat.le_of_not_lt hi)
    simp [alloc.vec.Vec.index_mut, Slice.index_mut_usize, Slice.index_usize, this, Functor.map] at h

end WorkstealDomainProofs

/-- `hx : (do let a ← m; k a) = ok y` から中間値 `a` と `ha : m = ok a` を取り出し、`hx` を続きの式に置き換える。
`a` には `⟨t, back⟩` のような分解パターンも書ける。 -/
macro "pstep " hx:ident " as " a:rcasesPat ha:ident : tactic =>
  `(tactic| (rw [WorkstealDomainProofs.bind_tc_eq_ok] at $hx:ident; obtain ⟨$a, $ha, $hx⟩ := $hx;
             try simp only [Aeneas.Std.uncurry_apply_pair] at $hx:ident))

/-- 残りの `bind` をすべて剥がし、最後の `ok (r, p') = ok (r', p'')` を等式に分解する。 -/
macro "pfinish " hx:ident : tactic =>
  `(tactic| (repeat (rw [WorkstealDomainProofs.bind_tc_eq_ok] at $hx:ident; obtain ⟨_, _, $hx⟩ := $hx;
                     try simp only [Aeneas.Std.uncurry_apply_pair] at $hx:ident)
             try simp only [WorkstealDomainProofs.ok_eq_ok_iff, Prod.mk.injEq] at $hx:ident))

/-- `let (t, back) ← Vec.index_mut v i` の段を剥がし、`t := v[i]`・`back := v.set i` に置き換える。 -/
macro "pmut " hx:ident : tactic =>
  `(tactic| (rw [WorkstealDomainProofs.bind_tc_eq_ok] at $hx:ident; obtain ⟨⟨_, _⟩, hm, $hx⟩ := $hx;
             obtain ⟨_, h1, h2⟩ := WorkstealDomainProofs.vec_index_mut_eq_ok hm; subst h1 h2; clear hm;
             try simp only [Aeneas.Std.uncurry_apply_pair, WorkstealDomainProofs.vec_set_set,
               WorkstealDomainProofs.vec_set_getElem_self] at $hx:ident))

/-- `let t ← Vec.index v i` の段を剥がし、`t := v[i]` に置き換える（境界の事実 `hi` を残す）。 -/
macro "pidx " hx:ident " as " hi:ident : tactic =>
  `(tactic| (rw [WorkstealDomainProofs.bind_tc_eq_ok] at $hx:ident; obtain ⟨_, hm, $hx⟩ := $hx;
             obtain ⟨$hi, h1⟩ := WorkstealDomainProofs.vec_index_eq_ok hm; subst h1; clear hm;
             try simp only [Aeneas.Std.uncurry_apply_pair, WorkstealDomainProofs.vec_set_set,
               WorkstealDomainProofs.vec_set_getElem_self] at $hx:ident))

/-- 同じ位置への更新を 1 回にまとめ、更新直後の読み取りを更新値へ簡約する。 -/
macro "pnorm" : tactic =>
  `(tactic| try simp only [WorkstealDomainProofs.vec_set_set, WorkstealDomainProofs.vec_set_getElem_self])
