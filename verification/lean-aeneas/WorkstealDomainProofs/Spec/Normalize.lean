import WorkstealDomainProofs.Spec.IssueSet

/-! `normalize_issue_list`（挿入ソートと隣接重複除去）の仕様：成功した結果は狭義昇順で、要素は入力と同じ。

挿入の内側ループは、整列済みの列 `L` の位置 `j` に 1 つの穴を持つ形 `take j L ++ y :: drop j L` を保ちながら、
`val` より大きい要素を 1 つずつ右へずらす。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 値の広義昇順。 -/
def Sle (l : List issue_number.IssueNumber) : Prop := l.Pairwise (fun a b => a.val ≤ b.val)

theorem set_middle {α : Type} (A B : List α) (y z : α) : (A ++ y :: B).set A.length z = A ++ z :: B := by
  induction A with
  | nil => simp
  | cons a A ih => simp [ih]

theorem set_middle2 {α : Type} (A B : List α) (a y z : α) :
    (A ++ a :: y :: B).set (A.length + 1) z = A ++ a :: z :: B := by
  induction A with
  | nil => simp
  | cons c A ih => simp [ih]

theorem mem_take_getElem {α : Type} {L : List α} {j : Nat} {a : α} (ha : a ∈ L.take j) :
    ∃ m, ∃ hm : m < L.length, m < j ∧ L[m] = a := by
  obtain ⟨m, hm, rfl⟩ := List.mem_iff_getElem.mp ha
  simp only [List.length_take, Nat.lt_min] at hm
  exact ⟨m, hm.2, hm.1, by simp⟩

theorem sorted_insert (L : List issue_number.IssueNumber) (j : Nat) (hj : j ≤ L.length) (hL : Sle L)
    (v : issue_number.IssueNumber) (hgt : ∀ x ∈ L.drop j, v.val < x.val)
    (hle : ∀ hpos : 0 < j, L[j - 1].val ≤ v.val) : Sle (L.take j ++ v :: L.drop j) := by
  have hL' : Sle (L.take j ++ L.drop j) := by rw [List.take_append_drop]; exact hL
  unfold Sle at hL' ⊢
  rw [List.pairwise_append] at hL'
  rw [List.pairwise_append, List.pairwise_cons]
  refine ⟨hL'.1, ⟨fun x hx => Nat.le_of_lt (hgt x hx), hL'.2.1⟩, ?_⟩
  intro a ha b hb
  rcases List.mem_cons.mp hb with rfl | hb
  · obtain ⟨m, hm, hmj, rfl⟩ := mem_take_getElem ha
    have hpos : 0 < j := by omega
    refine Nat.le_trans ?_ (hle hpos)
    by_cases hme : m = j - 1
    · subst hme; exact Nat.le_refl _
    · exact List.pairwise_iff_getElem.mp hL m (j - 1) hm (by omega) (by omega)
  · exact hL'.2.2 a ha b hb

/-- 挿入の内側ループ。 -/
theorem norm_inner_ok (L : List issue_number.IssueNumber) (val : issue_number.IssueNumber)
    (s : alloc.vec.Vec issue_number.IssueNumber) (j : Usize) (y0 : issue_number.IssueNumber)
    (hs : s.val = L.take j.val ++ y0 :: L.drop j.val) (hj : j.val ≤ L.length)
    (hgt : ∀ x ∈ L.drop j.val, val.val < x.val) {s' j'}
    (hx : issue_set.normalize_issue_list_loop0_loop0 s val j = ok (s', j')) :
    ∃ y, s'.val = L.take j'.val ++ y :: L.drop j'.val ∧ j'.val ≤ L.length ∧
      (∀ x ∈ L.drop j'.val, val.val < x.val) ∧
      (∀ (_hpos : 0 < j'.val) (hb : j'.val - 1 < L.length), L[j'.val - 1].val ≤ val.val) := by
  unfold issue_set.normalize_issue_list_loop0_loop0 at hx
  dsimp only at hx
  split at hx
  · rename_i hpos
    pstep hx as i hi
    have hij : i.val + 1 = j.val := (usize_sub_one_eq_ok hi).symm
    have hiL : i.val < L.length := by omega
    have hsi : ∀ (h : i.val < s.val.length), s.val[i.val] = L[i.val] := by
      intro h
      simp only [hs]
      rw [List.getElem_append_left (by simp; omega)]
      simp
    pidx hx as hb1
    pstep hx as i1 hi1
    pstep hx as i2 hi2
    have e1 := issue_get_eq hi1
    have e2 := issue_get_eq hi2
    rw [e1, e2] at hx
    split at hx
    · rename_i hgtv
      pidx hx as hb2
      pmut hx
      have hgtv' : val.val < L[i.val].val := by
        rw [hsi hb1] at hgtv; simpa [UScalar.lt_equiv] using hgtv
      refine norm_inner_ok L val _ i L[i.val] ?_ (by omega) ?_ hx
      · rw [alloc.vec.Vec.set_val_eq, hsi hb2, hs]
        have htk : L.take j.val = L.take i.val ++ [L[i.val]] := by
          rw [← hij, List.take_add_one, List.getElem?_eq_getElem hiL]; rfl
        have hdr : L.drop i.val = L[i.val] :: L.drop j.val := by
          rw [← hij]; exact List.drop_eq_getElem_cons hiL
        have hlen : (L.take i.val).length = i.val := by rw [List.length_take]; omega
        have h2 := set_middle2 (L.take i.val) (L.drop j.val) L[i.val] y0 L[i.val]
        rw [hlen, hij] at h2
        rw [htk, List.append_assoc, List.singleton_append, h2, hdr]
      · intro x hx'
        have hdr : L.drop i.val = L[i.val] :: L.drop j.val := by
          rw [← hij]; exact List.drop_eq_getElem_cons hiL
        rw [hdr] at hx'
        rcases List.mem_cons.mp hx' with rfl | hx'
        · exact hgtv'
        · exact hgt x hx'
    · rename_i hle
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl⟩ := hx
      refine ⟨y0, hs, hj, hgt, fun _ _ => ?_⟩
      have : ¬ val.val < L[i.val].val := by rw [hsi hb1] at hle; simpa [UScalar.lt_equiv] using hle
      have hji : j.val - 1 = i.val := by omega
      simp only [hji]
      omega
  · rename_i hz
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl⟩ := hx
    refine ⟨y0, hs, hj, hgt, fun hpos _ => ?_⟩
    exact absurd hpos (by scalar_tac)
termination_by j.val
decreasing_by scalar_tac

/-- 挿入ソートの外側ループ：広義昇順を保ち、入力の接頭辞の置換になる。 -/
theorem norm_outer_ok (issues : Slice issue_number.IssueNumber) (sorted : alloc.vec.Vec issue_number.IssueNumber)
    (i : Usize) (hs : Sle sorted.val) (hp : List.Perm sorted.val (issues.val.take i.val)) {out}
    (hx : issue_set.normalize_issue_list_loop0 issues sorted i = ok out) :
    Sle out.val ∧ List.Perm out.val issues.val := by
  unfold issue_set.normalize_issue_list_loop0 at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    rw [bind_tc_eq_ok] at hx
    obtain ⟨v, hv, hx⟩ := hx
    obtain ⟨hi, rfl⟩ := slice_index_eq_ok hv
    pstep hx as s1 hs1
    have hs1v := vec_push_eq_ok hs1
    pstep hx as j hj
    have hj' := usize_sub_one_eq_ok hj
    have hjv : j.val = sorted.val.length := by
      have : s1.val.length = sorted.val.length + 1 := by rw [hs1v]; simp
      rw [vec_len_val] at hj'
      omega
    pstep hx as ⟨s2, j1⟩ hin
    have hin' := norm_inner_ok sorted.val issues.val[i.val] s1 j issues.val[i.val]
      (by rw [hs1v, hjv]; simp) (by omega) (by rw [hjv]; simp) hin
    obtain ⟨y, hs2, hj1, hgt, hle⟩ := hin'
    pmut hx
    pstep hx as i3 hi3
    have hi3' := usize_add_one_eq_ok hi3
    refine norm_outer_ok issues _ i3 ?_ ?_ hx
    · rw [alloc.vec.Vec.set_val_eq, hs2]
      have hlen : (sorted.val.take j1.val).length = j1.val := by simp; omega
      have := set_middle (sorted.val.take j1.val) (sorted.val.drop j1.val) y issues.val[i.val]
      rw [hlen] at this
      rw [this]
      exact sorted_insert _ _ hj1 hs _ hgt (fun hpos => hle hpos (by omega))
    · rw [alloc.vec.Vec.set_val_eq, hs2, hi3']
      have hlen : (sorted.val.take j1.val).length = j1.val := by simp; omega
      have := set_middle (sorted.val.take j1.val) (sorted.val.drop j1.val) y issues.val[i.val]
      rw [hlen] at this
      rw [this, List.take_add_one, List.getElem?_eq_getElem hi]
      refine List.perm_middle.trans ?_
      have h1 : List.Perm (issues.val[i.val] :: sorted.val) (issues.val.take i.val ++ [issues.val[i.val]]) :=
        (hp.cons _).trans (List.perm_append_singleton _ _).symm
      rw [List.take_append_drop]
      simpa using h1
  · rename_i hge
    simp only [ok_eq_ok_iff] at hx
    subst hx
    refine ⟨hs, ?_⟩
    rw [List.take_of_length_le (by scalar_tac)] at hp
    exact hp
termination_by issues.val.length - i.val
decreasing_by scalar_tac

/-- 隣接重複除去：狭義昇順で、要素は入力の接頭辞と同じ、末尾は接頭辞の末尾。 -/
theorem norm_dedup_ok (S : alloc.vec.Vec issue_number.IssueNumber) (d : alloc.vec.Vec issue_number.IssueNumber)
    (k : Usize) (hS : Sle S.val) (hd : SortedNodup (nv d.val)) (hm : ∀ x, x ∈ d.val ↔ x ∈ S.val.take k.val)
    (hlast : d.val.getLast? = (S.val.take k.val).getLast?) {out}
    (hx : issue_set.normalize_issue_list_loop1 S d k = ok out) :
    SortedNodup (nv out.val) ∧ ∀ x, x ∈ out.val ↔ x ∈ S.val := by
  unfold issue_set.normalize_issue_list_loop1 at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    pidx hx as hk
    pstep hx as b hb
    simp only [alloc.vec.Vec.is_empty, ok_eq_ok_iff] at hb
    subst hb
    pstep hx as d1 hd1
    pstep hx as k1 hk1
    have hk1' := usize_add_one_eq_ok hk1
    have htk : S.val.take (k.val + 1) = S.val.take k.val ++ [S.val[k.val]] := by
      rw [List.take_add_one, List.getElem?_eq_getElem hk]; rfl
    have hmem1 : ∀ x, x ∈ S.val.take (k.val + 1) ↔ x ∈ S.val.take k.val ∨ x = S.val[k.val] := by
      intro x; rw [htk, List.mem_append, List.mem_singleton]
    have hlast1 : (S.val.take (k.val + 1)).getLast? = some S.val[k.val] := by
      rw [htk, List.getLast?_concat]
    have push_ok : (∀ x ∈ d.val, x.val < S.val[k.val].val) →
        SortedNodup (nv (d.val ++ [S.val[k.val]])) ∧
        (∀ x, x ∈ d.val ++ [S.val[k.val]] ↔ x ∈ S.val.take (k.val + 1)) ∧
        (d.val ++ [S.val[k.val]]).getLast? = (S.val.take (k.val + 1)).getLast? := by
      intro hlt'
      refine ⟨?_, ?_, ?_⟩
      · unfold SortedNodup nv
        rw [List.map_append, List.pairwise_append]
        refine ⟨hd, List.pairwise_singleton _ _, ?_⟩
        intro a ha b hb
        rw [List.map_cons, List.map_nil, List.mem_singleton] at hb
        subst hb
        obtain ⟨x, hx, rfl⟩ := List.mem_map.mp ha
        exact hlt' x hx
      · intro x; rw [hmem1, List.mem_append, List.mem_singleton, hm]
      · rw [hlast1, List.getLast?_concat]
    split at hd1
    · rename_i hemp
      have hd0 : d.val = [] := List.eq_nil_of_length_eq_zero (by simpa using hemp)
      have hk0 : k.val = 0 := by
        rw [hd0, List.getLast?_nil] at hlast
        have h2 : S.val.take k.val = [] := List.getLast?_eq_none_iff.mp hlast.symm
        have := congrArg List.length h2
        rw [List.length_take, List.length_nil] at this
        omega
      have hd1v := vec_push_eq_ok hd1
      obtain ⟨a1, a2, a3⟩ := push_ok (by intro x hx'; rw [hd0] at hx'; exact absurd hx' (List.not_mem_nil))
      exact norm_dedup_ok S d1 k1 hS (by rw [hd1v]; exact a1) (by rw [hd1v, hk1']; exact a2)
        (by rw [hd1v, hk1']; exact a3) hx
    · rename_i hne
      pstep hd1 as l1 hl1
      have hl1' := usize_sub_one_eq_ok hl1
      rw [vec_len_val] at hl1'
      pidx hd1 as hl
      pstep hd1 as b1 hb1
      have hdlen : 0 < d.val.length := by omega
      have hlv : l1.val = d.val.length - 1 := by omega
      have hlastd : d.val.getLast? = some d.val[l1.val] := by
        rw [List.getLast?_eq_getElem?]
        simp only [← hlv]
        exact List.getElem?_eq_getElem hl
      have hkpos : 0 < k.val := by
        by_contra hk0
        have h0 : k.val = 0 := by omega
        rw [h0, List.take_zero, List.getLast?_nil, hlastd] at hlast
        exact absurd hlast (by simp)
      have hlastS : d.val[l1.val] = S.val[k.val - 1] := by
        rw [hlastd, List.getLast?_eq_getElem?] at hlast
        rw [List.length_take, show min k.val S.val.length - 1 = k.val - 1 by omega,
          List.getElem?_take_of_lt (by omega), List.getElem?_eq_getElem (show k.val - 1 < S.val.length by omega)] at hlast
        exact Option.some.inj hlast
      have hall : ∀ x ∈ d.val, x.val ≤ S.val[k.val - 1].val := by
        intro x hx'
        obtain ⟨m, hmS, hmk, rfl⟩ := mem_take_getElem ((hm x).mp hx')
        by_cases hme : m = k.val - 1
        · subst hme; exact Nat.le_refl _
        · exact List.pairwise_iff_getElem.mp hS m (k.val - 1) hmS (by omega) (by omega)
      have hSle : S.val[k.val - 1].val ≤ S.val[k.val].val :=
        List.pairwise_iff_getElem.mp hS (k.val - 1) k.val (by omega) hk (by omega)
      have hb1' : b1 = decide (d.val[l1.val] ≠ S.val[k.val]) := by
        have := issueNumber_ne_eq d.val[l1.val] S.val[k.val]
        rw [this, ok_eq_ok_iff] at hb1
        exact hb1.symm
      split at hd1
      · rename_i hbt
        have hneq : d.val[l1.val] ≠ S.val[k.val] := by rw [hb1'] at hbt; simpa using hbt
        have hd1v := vec_push_eq_ok hd1
        obtain ⟨a1, a2, a3⟩ := push_ok (by
          intro x hx'
          have h1 := hall x hx'
          have h2 : S.val[k.val - 1].val ≠ S.val[k.val].val := by
            intro he; apply hneq; rw [hlastS]; exact u64_eq_iff.mpr he
          omega)
        exact norm_dedup_ok S d1 k1 hS (by rw [hd1v]; exact a1) (by rw [hd1v, hk1']; exact a2)
          (by rw [hd1v, hk1']; exact a3) hx
      · rename_i hbf
        have heq : d.val[l1.val] = S.val[k.val] := by
          rw [hb1'] at hbf; simp only [decide_eq_true_eq, not_not] at hbf; exact hbf
        simp only [ok_eq_ok_iff] at hd1
        subst hd1
        refine norm_dedup_ok S d k1 hS hd ?_ ?_ hx
        · intro x
          rw [hk1', hmem1, ← hm]
          constructor
          · exact Or.inl
          · rintro (h | rfl)
            · exact h
            · rw [← heq]; exact List.getElem_mem _
        · rw [hk1', hlast1, hlastd, heq]
  · rename_i hge
    simp only [ok_eq_ok_iff] at hx
    subst hx
    refine ⟨hd, fun x => ?_⟩
    rw [hm, List.take_of_length_le (by scalar_tac)]
termination_by S.val.length - k.val
decreasing_by all_goals omega

/-- 正規化の結果は狭義昇順で、要素は入力と同じ。 -/
theorem normalize_issue_list_ok (issues : Slice issue_number.IssueNumber) {out}
    (hx : issue_set.normalize_issue_list issues = ok out) :
    SortedNodup (nv out.val) ∧ ∀ x, x ∈ out.val ↔ x ∈ issues.val := by
  unfold issue_set.normalize_issue_list at hx
  pstep hx as S hS
  obtain ⟨hsle, hperm⟩ := norm_outer_ok issues _ 0#usize (by simp [Sle]) (by simp) hS
  obtain ⟨h1, h2⟩ := norm_dedup_ok S _ 0#usize hsle (by simp [SortedNodup, nv]) (by simp) (by simp) hx
  exact ⟨h1, fun x => (h2 x).trans hperm.mem_iff⟩

end WorkstealDomainProofs
