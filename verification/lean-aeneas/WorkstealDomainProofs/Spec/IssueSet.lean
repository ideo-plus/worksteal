import WorkstealDomainProofs.Spec.Eq
import WorkstealDomainProofs.Spec.PrConflict

/-! `issue_set` の集合演算と Issue 衝突検査の仕様（成功時の値）。

整列（狭義昇順）が要る入力は補題ごとに異なる。`contains_issue` は走査する列、`has_common_issue` の 2 ポインタ走査は
両方の列の整列を前提にする（整列していないと共通要素を見落とす）。`filter_internal_blockers_loop_ok` が要るのは
`linked` 側の整列だけで、依存側の列は整列していなくてもよい（結果は依存側の順序のまま `linked` の要素を除いた列）。
公開関数 `filter_internal_blockers` は両方の列を正規化してからこのループを呼ぶ。整列の根拠は
`WellFormed.linked_sorted` と `normalize_issue_list` の結果である。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 値の列。 -/
def nv (l : List issue_number.IssueNumber) : List Nat := l.map (·.val)

theorem nv_eq_issuesN (v : alloc.vec.Vec issue_number.IssueNumber) : nv v.val = issuesN v := rfl

theorem slice_index_eq_ok {α : Type} {s : Slice α} {i : Usize} {x : α} (h : Slice.index_usize s i = ok x) :
    ∃ hi : i.val < s.val.length, x = s.val[i.val] := by
  by_cases hi : i.val < s.val.length
  · refine ⟨hi, ?_⟩
    simp [Slice.index_usize, List.getElem?_eq_getElem hi] at h
    exact h.symm
  · have : s.val[i.val]? = none := List.getElem?_eq_none (Nat.le_of_not_lt hi)
    simp [Slice.index_usize, this] at h

theorem issue_get_eq {x y : issue_number.IssueNumber} (h : issue_number.IssueNumber.get x = ok y) : y = x := by
  simp only [issue_number.IssueNumber.get, ok_eq_ok_iff] at h
  exact h.symm

theorem u64_eq_iff {a b : Std.U64} : a = b ↔ a.val = b.val := by
  constructor
  · rintro rfl; rfl
  · intro h; exact UScalar.eq_of_val_eq h

theorem drop_cons_nv {l : List issue_number.IssueNumber} {i : Nat} (hi : i < l.length) :
    nv (l.drop i) = l[i].val :: nv (l.drop (i + 1)) := by
  rw [List.drop_eq_getElem_cons hi]; rfl

theorem contains_issue_loop_ok (s : Slice issue_number.IssueNumber) (t : issue_number.IssueNumber) (i : Usize)
    {b : Bool} (hs : SortedNodup (nv (s.val.drop i.val)))
    (hx : issue_set.contains_issue_loop s t i = ok b) : (b = true ↔ t.val ∈ nv (s.val.drop i.val)) := by
  unfold issue_set.contains_issue_loop at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    rw [bind_tc_eq_ok] at hx
    obtain ⟨x, hxi, hx⟩ := hx
    obtain ⟨hi, rfl⟩ := slice_index_eq_ok hxi
    pstep hx as v hv
    pstep hx as tv htv
    have hv' := issue_get_eq hv
    have htv' := issue_get_eq htv
    rw [hv', htv'] at hx
    clear hv htv hv' htv'
    have hd := drop_cons_nv hi
    rw [hd] at hs ⊢
    rw [SortedNodup, List.pairwise_cons] at hs
    split at hx
    · rename_i heq
      simp only [ok_eq_ok_iff] at hx
      subst hx
      simp [u64_eq_iff.mp heq]
    · rename_i hne
      have hne' : s.val[i.val].val ≠ t.val := fun h => hne (u64_eq_iff.mpr h)
      split at hx
      · rename_i hgt
        simp only [ok_eq_ok_iff] at hx
        subst hx
        have hgt' : t.val < s.val[i.val].val := by simpa [UScalar.lt_equiv] using hgt
        simp only [Bool.false_eq_true, false_iff, List.mem_cons, not_or]
        refine ⟨fun h => hne' h.symm, fun hm => ?_⟩
        have := hs.1 _ hm
        omega
      · pstep hx as i3 hi3
        have hi3' := usize_add_one_eq_ok hi3
        have ih := contains_issue_loop_ok s t i3 (by rw [hi3']; exact hs.2) hx
        rw [ih, hi3']
        simp only [List.mem_cons]
        constructor
        · exact Or.inr
        · rintro (h | h)
          · exact absurd h.symm hne'
          · exact h
  · rename_i hge
    simp only [ok_eq_ok_iff] at hx
    subst hx
    have : s.val.drop i.val = [] := List.drop_eq_nil_of_le (by scalar_tac)
    simp [this, nv]
termination_by s.val.length - i.val
decreasing_by scalar_tac

theorem has_common_issue_loop_ok (a b : Slice issue_number.IssueNumber) (i j : Usize) {r : Bool}
    (ha : SortedNodup (nv (a.val.drop i.val))) (hb : SortedNodup (nv (b.val.drop j.val)))
    (hx : issue_set.has_common_issue_loop a b i j = ok r) :
    (r = false → (nv (a.val.drop i.val)).Disjoint (nv (b.val.drop j.val))) := by
  unfold issue_set.has_common_issue_loop at hx
  dsimp only at hx
  split at hx
  · rename_i hia
    split at hx
    · rename_i hjb
      rw [bind_tc_eq_ok] at hx
      obtain ⟨xa, hxa, hx⟩ := hx
      obtain ⟨hi, rfl⟩ := slice_index_eq_ok hxa
      pstep hx as va hva
      rw [bind_tc_eq_ok] at hx
      obtain ⟨xb, hxb, hx⟩ := hx
      obtain ⟨hj, rfl⟩ := slice_index_eq_ok hxb
      pstep hx as vb hvb
      have e1 := issue_get_eq hva
      have e2 := issue_get_eq hvb
      subst e1 e2
      have hda := drop_cons_nv hi
      have hdb := drop_cons_nv hj
      split at hx
      · simp only [ok_eq_ok_iff] at hx; subst hx; simp
      · rename_i hne
        have hne' : a.val[i.val].val ≠ b.val[j.val].val := fun h => hne (u64_eq_iff.mpr h)
        rw [hda] at ha
        rw [hdb] at hb
        rw [SortedNodup, List.pairwise_cons] at ha hb
        split at hx
        · rename_i hlt
          have hlt' : a.val[i.val].val < b.val[j.val].val := by simpa [UScalar.lt_equiv] using hlt
          pstep hx as i3 hi3
          have hi3' := usize_add_one_eq_ok hi3
          intro hr
          have ih := has_common_issue_loop_ok a b i3 j (by rw [hi3']; exact ha.2) (by rw [hdb]; exact List.pairwise_cons.mpr hb) hx hr
          rw [hi3'] at ih
          rw [hda, hdb]
          intro x hxa hxb
          rcases List.mem_cons.mp hxa with rfl | hxa'
          · rcases List.mem_cons.mp hxb with h | hxb'
            · exact hne' h
            · have := hb.1 _ hxb'; omega
          · rw [hdb] at ih; exact ih hxa' hxb
        · rename_i hge
          have hgt' : b.val[j.val].val < a.val[i.val].val := by
            have : ¬ a.val[i.val].val < b.val[j.val].val := by simpa [UScalar.lt_equiv] using hge
            omega
          pstep hx as j3 hj3
          have hj3' := usize_add_one_eq_ok hj3
          intro hr
          have ih := has_common_issue_loop_ok a b i j3 (by rw [hda]; exact List.pairwise_cons.mpr ha) (by rw [hj3']; exact hb.2) hx hr
          rw [hj3'] at ih
          rw [hda, hdb]
          intro x hxa hxb
          rcases List.mem_cons.mp hxb with rfl | hxb'
          · rcases List.mem_cons.mp hxa with h | hxa'
            · exact hne' h.symm
            · have := ha.1 _ hxa'; omega
          · rw [hda] at ih; exact ih hxa hxb'
    · rename_i hjb
      intro _
      have : b.val.drop j.val = [] := List.drop_eq_nil_of_le (by scalar_tac)
      simp [this, nv]
  · rename_i hia
    intro _
    have : a.val.drop i.val = [] := List.drop_eq_nil_of_le (by scalar_tac)
    simp [this, nv]
termination_by (a.val.length - i.val) + (b.val.length - j.val)
decreasing_by all_goals scalar_tac

theorem vec_deref_val {α : Type} (v : alloc.vec.Vec α) : (alloc.vec.Vec.deref v).val = v.val := by
  simp [alloc.vec.Vec.deref]

/-- 外部依存の抽出：依存の列から、整列済みの `linked` に含まれるものを除く（依存側の整列は前提にしない）。 -/
theorem filter_internal_blockers_loop_ok (nl nb ext : alloc.vec.Vec issue_number.IssueNumber) (i : Usize) {out}
    (hl : SortedNodup (nv nl.val))
    (hext : nv ext.val = (nv (nb.val.take i.val)).filter (fun x => x ∉ nv nl.val))
    (hx : issue_set.filter_internal_blockers_loop nl nb ext i = ok out) :
    nv out.val = (nv nb.val).filter (fun x => x ∉ nv nl.val) := by
  unfold issue_set.filter_internal_blockers_loop at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    pidx hx as hi
    pstep hx as b hb
    have hc := contains_issue_loop_ok _ _ 0#usize (by simpa [vec_deref_val] using hl) hb
    simp only [vec_deref_val] at hc
    pstep hx as e1 he1
    pstep hx as i2 hi2
    have hi2' := usize_add_one_eq_ok hi2
    refine filter_internal_blockers_loop_ok nl nb e1 i2 hl ?_ hx
    rw [hi2', List.take_add_one, List.getElem?_eq_getElem hi]
    simp only [nv, List.map_append, Option.toList_some, List.map_cons, List.map_nil, List.filter_append] at hext ⊢
    split at he1
    · rename_i hbt
      simp only [ok_eq_ok_iff] at he1
      subst he1
      rw [hext]
      have : nb.val[i.val].val ∈ nv nl.val := hc.mp hbt
      simp [nv] at this
      simp [this]
    · rename_i hbf
      rw [vec_push_eq_ok he1]
      have hnot : ∀ y ∈ nl.val, ¬ y.val = nb.val[i.val].val := fun y hy he =>
        hbf (hc.mpr (by simp only [nv, List.mem_map]; exact ⟨y, hy, he⟩))
      rw [List.map_append, hext]
      simp
      exact (List.filter_eq_self.mpr (by simpa using hnot)).symm
  · rename_i hge
    simp only [ok_eq_ok_iff] at hx
    subst hx
    rw [hext, List.take_of_length_le (by scalar_tac)]
termination_by nb.val.length - i.val
decreasing_by scalar_tac

set_option maxHeartbeats 1000000 in
/-- Issue 衝突検査が偽なら、無視位置以外のアクティブなタスクの `linked_issues` は与えた列と交わらない。 -/
theorem has_active_issue_conflict_loop_ok (p : repo_pool.RepoPool) (L : Slice issue_number.IssueNumber)
    (ign : Option Usize) (i : Usize) (hL : SortedNodup (nv L.val))
    (hsorted : ∀ t ∈ p.tasks.val, SortedNodup (issuesN t.linked_issues))
    (hx : pool_queries.has_active_issue_conflict_loop p L ign i = ok false) :
    ∀ k (hk : k < p.tasks.val.length), i.val ≤ k → ign.map (·.val) ≠ some k →
      isActive p.tasks.val[k].state = true → (issuesN p.tasks.val[k].linked_issues).Disjoint (nv L.val) := by
  unfold pool_queries.has_active_issue_conflict_loop at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    pstep hx as skip hskip
    have ih : ∀ {i2 : Usize}, i2.val = i.val + 1 →
        pool_queries.has_active_issue_conflict_loop p L ign i2 = ok false →
        ∀ k (hk : k < p.tasks.val.length), i.val + 1 ≤ k → ign.map (·.val) ≠ some k →
          isActive p.tasks.val[k].state = true → (issuesN p.tasks.val[k].linked_issues).Disjoint (nv L.val) := by
      intro i2 hi2 h2 k hk hik
      exact has_active_issue_conflict_loop_ok p L ign i2 hL hsorted h2 k hk (by omega)
    split at hx
    · rename_i hsk
      pstep hx as i2 hi2
      have hi2' := usize_add_one_eq_ok hi2
      intro k hk hik hign
      by_cases hki : k = i.val
      · subst hki
        cases ign with
        | none => simp at hskip; subst hskip; simp at hsk
        | some idx =>
          simp only [ok_eq_ok_iff] at hskip; subst hskip
          simp only [decide_eq_true_eq] at hsk
          simp [hsk] at hign
      · exact ih hi2' hx k hk (by omega) hign
    · rename_i hsk
      pidx hx as hi
      pstep hx as b hb
      have hb' := spec_of_eq_ok (is_active_spec _) hb
      split at hx
      · rename_i hbt
        pstep hx as b1 hb1
        split at hx
        · simp at hx
        · rename_i hb1f
          pstep hx as i2 hi2
          have hi2' := usize_add_one_eq_ok hi2
          have hdis := has_common_issue_loop_ok _ _ 0#usize 0#usize
            (by simpa [vec_deref_val, nv_eq_issuesN] using hsorted _ (List.getElem_mem hi))
            (by simpa using hL) hb1 (by simpa using hb1f)
          simp only [vec_deref_val] at hdis
          intro k hk hik hign
          by_cases hki : k = i.val
          · subst hki; exact fun _ => hdis
          · exact ih hi2' hx k hk (by omega) hign
      · rename_i hbf
        pstep hx as i2 hi2
        have hi2' := usize_add_one_eq_ok hi2
        intro k hk hik hign hact
        by_cases hki : k = i.val
        · subst hki; rw [hb'] at hbf; exact absurd hact hbf
        · exact ih hi2' hx k hk (by omega) hign hact
  · rename_i hge
    intro k hk hik
    exact absurd hk (by scalar_tac)
termination_by p.tasks.val.length - i.val
decreasing_by scalar_tac

end WorkstealDomainProofs
