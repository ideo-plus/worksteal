import WorkstealDomainProofs.Invariant.Core

/-! 核の列（`WFCore`）に対する更新補題。遷移の保存証明は、抽出コードの結果をこれらの更新の形へ写して閉じる。

- `wfcore_set_weak`：割当の有無とリースを変えず、アクティブ性を失う方向にしか状態を変えない 1 件更新
- `wfcore_set_pr`：PR だけを変える 1 件更新（他のアクティブなタスクがその PR を持たない） -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem getElem_set_cases {α : Type} {l : List α} {i k : Nat} {x : α} (hk : k < (l.set i x).length) :
    (l.set i x)[k] = if i = k then x else l[k]'(by simpa using hk) := by
  rw [List.getElem_set]

/-- 位置更新した列の要素は、更新値か、更新位置以外の元の要素。 -/
theorem mem_set_cases {α : Type} {l : List α} {i : Nat} {x t : α} (ht : t ∈ l.set i x) :
    t = x ∨ ∃ k, ∃ hk : k < l.length, k ≠ i ∧ l[k] = t := by
  obtain ⟨k, hk, rfl⟩ := List.mem_iff_getElem.mp ht
  rw [getElem_set_cases]
  by_cases hik : i = k
  · simp [hik]
  · right
    exact ⟨k, by simpa using hk, fun h => hik h.symm, by simp [hik]⟩

theorem mem_set_of_ne {α : Type} {l : List α} {i k : Nat} {x : α} (hk : k < l.length) (hki : k ≠ i) :
    l[k] ∈ l.set i x := by
  have : (l.set i x)[k]'(by simpa using hk) = l[k] := by
    rw [getElem_set_cases]; simp [Ne.symm hki]
  rw [← this]
  exact List.getElem_mem _

theorem mem_set_self {α : Type} {l : List α} {i : Nat} {x : α} (hi : i < l.length) : x ∈ l.set i x :=
  List.mem_iff_getElem.mpr ⟨i, by simpa using hi, by simp⟩

/-- 写像の像が重複しない列で、像が等しい 2 要素は同じ位置にある。 -/
theorem nodup_map_index_eq {α β : Type} {l : List α} {f : α → β} (hnd : (l.map f).Nodup) {a b : Nat}
    (ha : a < l.length) (hb : b < l.length) (h : f l[a] = f l[b]) : a = b := by
  have := (List.Nodup.getElem_inj_iff hnd (i := a) (j := b) (hi := by simpa using ha) (hj := by simpa using hb)).mp
    (by simpa using h)
  exact this

/-- 添字版の `Pairwise` 更新：更新値が元の値より弱い関係しか要求しなければ、`Pairwise` は保たれる。 -/
theorem pairwise_set_of {α : Type} {P : α → α → Prop} {l : List α} {i : Nat} {x : α} (hp : l.Pairwise P)
    (h1 : ∀ k (hk : k < l.length) (hi : i < l.length), k ≠ i → P l[i] l[k] → P x l[k])
    (h2 : ∀ k (hk : k < l.length) (hi : i < l.length), k ≠ i → P l[k] l[i] → P l[k] x) :
    (l.set i x).Pairwise P := by
  rw [List.pairwise_iff_getElem] at hp ⊢
  intro a b ha hb hab
  have ha' : a < l.length := by simpa using ha
  have hb' : b < l.length := by simpa using hb
  rw [getElem_set_cases, getElem_set_cases]
  by_cases hia : i = a
  · subst hia
    have hib : ¬ i = b := by omega
    simp only [↓reduceIte, hib]
    exact h1 b hb' ha' (by omega) (hp i b ha' hb' hab)
  · by_cases hib : i = b
    · subst hib
      simp only [hia, ↓reduceIte]
      exact h2 a ha' hb' (by omega) (hp a i ha' hb' hab)
    · simp only [hia, hib, ↓reduceIte]
      exact hp a b ha' hb' hab

/-- 要素の像が変わらない位置更新は、写像の結果を変えない。 -/
theorem map_set_of_eq {α β : Type} (l : List α) (f : α → β) (i : Nat) (x : α)
    (h : ∀ hi : i < l.length, f x = f l[i]) : (l.set i x).map f = l.map f := by
  by_cases hi : i < l.length
  · rw [List.map_set, h hi]
    have : f l[i] = (l.map f)[i]'(by simpa using hi) := by simp
    rw [this, List.set_getElem_self]
  · rw [List.set_eq_of_length_le (Nat.le_of_not_lt hi)]

theorem map_set_eq_of {α β : Type} {l : List α} {f : α → β} {i : Nat} {x : α} (_hi : i < l.length)
    (h : f x = f l[i]) : (l.set i x).map f = l.map f :=
  map_set_of_eq l f i x (fun _ => h)

theorem filterMap_eq_of_map_eq {α β : Type} {l l' : List α} {f : α → Option β} (h : l.map f = l'.map f) :
    l.filterMap f = l'.filterMap f := by
  have e1 : l.filterMap f = (l.map f).filterMap id := by rw [List.filterMap_map]; rfl
  have e2 : l'.filterMap f = (l'.map f).filterMap id := by rw [List.filterMap_map]; rfl
  rw [e1, e2, h]

/-- リースのない値で置き換えた列の有効リースは、元の列の有効リースの部分列。 -/
theorem filterMap_set_none_sublist {α β : Type} (l : List α) (f : α → Option β) (i : Nat) (x : α) (hx : f x = none) :
    List.Sublist ((l.set i x).filterMap f) (l.filterMap f) := by
  induction l generalizing i with
  | nil => simp
  | cons a l ih =>
    cases i with
    | zero =>
      simp only [List.set_cons_zero, List.filterMap_cons, hx]
      cases f a
      · exact List.Sublist.refl _
      · exact List.sublist_cons_self _ _
    | succ i =>
      simp only [List.set_cons_succ, List.filterMap_cons]
      cases f a
      · exact ih i
      · exact (ih i).cons_cons _

/-- 割当の有無とリースを変えず、アクティブ性を失う方向にしか状態を変えない更新。 -/
structure TWeak (a b : TCore) : Prop where
  key : b.key = a.key
  linked : b.linked = a.linked
  blocked : b.blocked = a.blocked
  pr : b.pr = a.pr
  lease : b.lease = a.lease
  assigned : b.state = .Assigned ↔ a.state = .Assigned
  active : isActive b.state = true → isActive a.state = true

theorem wfcore_set_weak {ts : List TCore} {ss : List SCore} {m e : Nat} (h : WFCore ts ss m e) {i : Nat}
    (hi : i < ts.length) {x : TCore} (hw : TWeak ts[i] x) : WFCore (ts.set i x) ss m e := by
  have mem : ∀ t ∈ ts.set i x, ∃ t0 ∈ ts, TWeak t0 t := by
    intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · exact ⟨_, List.getElem_mem hi, hw⟩
    · exact ⟨_, List.getElem_mem hk, ⟨rfl, rfl, rfl, rfl, rfl, Iff.rfl, id⟩⟩
  refine ⟨?_, h.worker_keys_nodup, h.slots_le_cap, ?_, ?_, ?_, h.leased_has_task, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [map_set_eq_of hi hw.key]; exact h.task_keys_nodup
  · intro t ht
    obtain ⟨t0, ht0, w⟩ := mem t ht
    rw [w.assigned, w.lease]; exact h.assigned_iff_lease t0 ht0
  · intro t ht l hl
    obtain ⟨t0, ht0, w⟩ := mem t ht
    rw [w.lease] at hl
    rw [w.key]; exact h.lease_to_slot t0 ht0 l hl
  · intro s hs k hk
    obtain ⟨hle, t0, ht0, hk0, l, hl, hw0⟩ := h.slot_to_lease s hs k hk
    refine ⟨hle, ?_⟩
    obtain ⟨j, hj, rfl⟩ := List.mem_iff_getElem.mp ht0
    by_cases hji : j = i
    · subst hji
      exact ⟨x, mem_set_self hi, by rw [hw.key, hk0], l, by rw [hw.lease, hl], hw0⟩
    · exact ⟨ts[j], mem_set_of_ne hj hji, hk0, l, hl, hw0⟩
  · intro t ht l hl
    obtain ⟨t0, ht0, w⟩ := mem t ht
    rw [w.lease] at hl; exact h.epochs_lt_next t0 ht0 l hl
  · have : (ts.set i x).filterMap (·.lease) = ts.filterMap (·.lease) :=
      filterMap_eq_of_map_eq (map_set_eq_of hi hw.lease)
    rw [this]; exact h.epochs_nodup
  · intro t ht; obtain ⟨t0, ht0, w⟩ := mem t ht; rw [w.linked]; exact h.linked_sorted t0 ht0
  · intro t ht; obtain ⟨t0, ht0, w⟩ := mem t ht; rw [w.blocked]; exact h.blocked_sorted t0 ht0
  · intro t ht; obtain ⟨t0, ht0, w⟩ := mem t ht; rw [w.blocked, w.linked]; exact h.blocked_disj_linked t0 ht0
  · intro t ht ha; obtain ⟨t0, ht0, w⟩ := mem t ht
    rw [w.blocked]; exact h.assigned_unblocked t0 ht0 (w.assigned.mp ha)
  · refine pairwise_set_of h.issue_disjoint ?_ ?_
    · intro k hk hi' _ hP ha hb; rw [hw.linked]; exact hP (hw.active ha) hb
    · intro k hk hi' _ hP ha hb; rw [hw.linked]; exact hP ha (hw.active hb)
  · refine pairwise_set_of h.pr_unique ?_ ?_
    · intro k hk hi' _ hP ha hb n hn; rw [hw.pr] at hn; exact hP (hw.active ha) hb n hn
    · intro k hk hi' _ hP ha hb n hn; rw [hw.pr]; exact hP ha (hw.active hb) n hn

/-- PR だけを `pr` に変える 1 件更新。他のアクティブなタスクが `pr` を持たなければ保たれる。 -/
theorem wfcore_set_pr {ts : List TCore} {ss : List SCore} {m e : Nat} (h : WFCore ts ss m e) {i : Nat}
    (hi : i < ts.length) {pr : pr_number.PrNumber}
    (hconf : ∀ k (hk : k < ts.length), k ≠ i → isActive ts[k].state = true → ts[k].pr ≠ some pr) :
    WFCore (ts.set i ⟨ts[i].key, ts[i].linked, ts[i].blocked, ts[i].state, some pr, ts[i].lease⟩) ss m e := by
  generalize hx : (⟨ts[i].key, ts[i].linked, ts[i].blocked, ts[i].state, some pr, ts[i].lease⟩ : TCore) = x
  have mem : ∀ t ∈ ts.set i x, ∃ t0 ∈ ts, t.key = t0.key ∧ t.linked = t0.linked ∧ t.blocked = t0.blocked ∧
      t.state = t0.state ∧ t.lease = t0.lease := by
    intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · subst hx; exact ⟨_, List.getElem_mem hi, rfl, rfl, rfl, rfl, rfl⟩
    · exact ⟨_, List.getElem_mem hk, rfl, rfl, rfl, rfl, rfl⟩
  refine ⟨?_, h.worker_keys_nodup, h.slots_le_cap, ?_, ?_, ?_, h.leased_has_task, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [map_set_eq_of hi (by subst hx; rfl)]; exact h.task_keys_nodup
  · intro t ht
    obtain ⟨t0, ht0, hk, -, -, hs, hl⟩ := mem t ht
    rw [hs, hl]; exact h.assigned_iff_lease t0 ht0
  · intro t ht l hl
    obtain ⟨t0, ht0, hk, -, -, -, hl0⟩ := mem t ht
    rw [hl0] at hl; rw [hk]; exact h.lease_to_slot t0 ht0 l hl
  · intro s hs k hk
    obtain ⟨hle, t0, ht0, hk0, l, hl, hw0⟩ := h.slot_to_lease s hs k hk
    refine ⟨hle, ?_⟩
    obtain ⟨j, hj, rfl⟩ := List.mem_iff_getElem.mp ht0
    by_cases hji : j = i
    · subst hji
      exact ⟨x, mem_set_self hi, by subst hx; exact hk0, l, by subst hx; exact hl, hw0⟩
    · exact ⟨ts[j], mem_set_of_ne hj hji, hk0, l, hl, hw0⟩
  · intro t ht l hl
    obtain ⟨t0, ht0, -, -, -, -, hl0⟩ := mem t ht
    rw [hl0] at hl; exact h.epochs_lt_next t0 ht0 l hl
  · have : (ts.set i x).filterMap (·.lease) = ts.filterMap (·.lease) :=
      filterMap_eq_of_map_eq (map_set_eq_of hi (by subst hx; rfl))
    rw [this]; exact h.epochs_nodup
  · intro t ht; obtain ⟨t0, ht0, -, hl, -⟩ := mem t ht; rw [hl]; exact h.linked_sorted t0 ht0
  · intro t ht; obtain ⟨t0, ht0, -, -, hb, -⟩ := mem t ht; rw [hb]; exact h.blocked_sorted t0 ht0
  · intro t ht; obtain ⟨t0, ht0, -, hl, hb, -⟩ := mem t ht; rw [hb, hl]; exact h.blocked_disj_linked t0 ht0
  · intro t ht ha; obtain ⟨t0, ht0, -, -, hb, hs, -⟩ := mem t ht
    rw [hb]; rw [hs] at ha; exact h.assigned_unblocked t0 ht0 ha
  · subst hx; exact pairwise_set_of h.issue_disjoint (fun _ _ _ _ hP => hP) (fun _ _ _ _ hP => hP)
  · subst hx
    refine pairwise_set_of h.pr_unique ?_ ?_
    · intro k hk hi' hki _ ha hb n hn
      simp only [Option.some.injEq] at hn
      subst hn
      exact hconf k hk hki hb
    · intro k hk hi' hki _ ha hb n hn hpr
      simp only [Option.some.injEq] at hpr
      subst hpr
      exact hconf k hk hki ha hn

/-- リースを持たない値で置き換え、別の値を差し込むと、有効リースの列は差し込んだ値を先頭に置いた置換になる。 -/
theorem filterMap_set_some_perm {α β : Type} (l : List α) (f : α → Option β) (i : Nat) (hi : i < l.length)
    (hnone : f l[i] = none) (x : α) (y : β) (hx : f x = some y) :
    List.Perm ((l.set i x).filterMap f) (y :: l.filterMap f) := by
  induction l generalizing i with
  | nil => simp at hi
  | cons a l ih =>
    cases i with
    | zero =>
      simp only [List.getElem_cons_zero] at hnone
      simp [hnone, hx]
    | succ i =>
      simp only [List.getElem_cons_succ] at hnone
      simp only [List.set_cons_succ, List.filterMap_cons]
      have := ih i (by simpa using hi) hnone
      cases f a with
      | none => exact this
      | some b => exact (this.cons b).trans (List.Perm.swap y b _)

/-- 1 件のリースを解放する更新：タスク `i`（リース `l` を保持）を割当なし・リースなしへ、`l` のワーカーのスロット `j` を
非稼働・担当なしへ。 -/
theorem wfcore_release {ts : List TCore} {ss : List SCore} {m e : Nat} (h : WFCore ts ss m e)
    {i j : Nat} (hi : i < ts.length) (hj : j < ss.length) {l : LCore} (hl : ts[i].lease = some l)
    (hsj : ss[j].wk = l.wk) {x : TCore} (hxk : x.key = ts[i].key) (hxl : x.linked = ts[i].linked)
    (hxb : x.blocked = ts[i].blocked) (hxp : x.pr = ts[i].pr) (hxn : x.lease = none)
    (hxs : x.state ≠ .Assigned) (hxa : isActive x.state = true → isActive ts[i].state = true) :
    WFCore (ts.set i x) (ss.set j ⟨ss[j].wk, false, none⟩) m e := by
  have keyEq : ∀ k (hk : k < ts.length), ts[k].key = ts[i].key → k = i := fun k hk hkey =>
    nodup_map_index_eq h.task_keys_nodup hk hi hkey
  have wkEq : ∀ q (hq : q < ss.length), ss[q].wk = ss[j].wk → q = j := fun q hq hw =>
    nodup_map_index_eq h.worker_keys_nodup hq hj hw
  have hcur : ss[j].cur = some ts[i].key := by
    obtain ⟨_, s, hs, hsw, _, hsc⟩ := h.lease_to_slot _ (List.getElem_mem hi) l hl
    obtain ⟨q, hq, rfl⟩ := List.mem_iff_getElem.mp hs
    have hqj := wkEq q hq (by rw [hsw, hsj])
    subst hqj
    exact hsc
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [map_set_eq_of hi hxk]; exact h.task_keys_nodup
  · rw [map_set_eq_of (f := fun s : SCore => s.wk) (x := ⟨ss[j].wk, false, none⟩) hj rfl]
    exact h.worker_keys_nodup
  · simpa using h.slots_le_cap
  · intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · simp [hxn, hxs]
    · exact h.assigned_iff_lease _ (List.getElem_mem hk)
  · intro t ht l' hl'
    rcases mem_set_cases ht with rfl | ⟨k, hk, hki, rfl⟩
    · simp [hxn] at hl'
    · obtain ⟨htk, s, hs, hsw, hsle, hsc⟩ := h.lease_to_slot _ (List.getElem_mem hk) l' hl'
      refine ⟨htk, s, ?_, hsw, hsle, hsc⟩
      obtain ⟨q, hq, rfl⟩ := List.mem_iff_getElem.mp hs
      have hqj : q ≠ j := by
        rintro rfl
        rw [hcur, Option.some.injEq] at hsc
        exact hki (keyEq k hk hsc.symm)
      exact mem_set_of_ne hq hqj
  · intro s hs k hk
    rcases mem_set_cases hs with rfl | ⟨q, hq, hqj, rfl⟩
    · simp at hk
    · obtain ⟨hle, t, ht, htk, l', hl', hw'⟩ := h.slot_to_lease _ (List.getElem_mem hq) k hk
      refine ⟨hle, t, ?_, htk, l', hl', hw'⟩
      obtain ⟨r, hr, rfl⟩ := List.mem_iff_getElem.mp ht
      have hri : r ≠ i := by
        rintro rfl
        rw [hl, Option.some.injEq] at hl'
        subst hl'
        exact hqj (wkEq q hq (by rw [← hw', hsj]))
      exact mem_set_of_ne hr hri
  · intro s hs hle
    rcases mem_set_cases hs with rfl | ⟨q, hq, _, rfl⟩
    · simp at hle
    · exact h.leased_has_task _ (List.getElem_mem hq) hle
  · intro t ht l' hl'
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · simp [hxn] at hl'
    · exact h.epochs_lt_next _ (List.getElem_mem hk) l' hl'
  · exact h.epochs_nodup.sublist ((filterMap_set_none_sublist ts (·.lease) i x hxn).map _)
  · intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · rw [hxl]; exact h.linked_sorted _ (List.getElem_mem hi)
    · exact h.linked_sorted _ (List.getElem_mem hk)
  · intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · rw [hxb]; exact h.blocked_sorted _ (List.getElem_mem hi)
    · exact h.blocked_sorted _ (List.getElem_mem hk)
  · intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · rw [hxb, hxl]; exact h.blocked_disj_linked _ (List.getElem_mem hi)
    · exact h.blocked_disj_linked _ (List.getElem_mem hk)
  · intro t ht ha
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · exact absurd ha hxs
    · exact h.assigned_unblocked _ (List.getElem_mem hk) ha
  · refine pairwise_set_of h.issue_disjoint ?_ ?_
    · intro k hk hi' _ hP ha hb; rw [hxl]; exact hP (hxa ha) hb
    · intro k hk hi' _ hP ha hb; rw [hxl]; exact hP ha (hxa hb)
  · refine pairwise_set_of h.pr_unique ?_ ?_
    · intro k hk hi' _ hP ha hb n hn; rw [hxp] at hn; exact hP (hxa ha) hb n hn
    · intro k hk hi' _ hP ha hb n hn; rw [hxp]; exact hP ha (hxa hb) n hn

/-- 割当の更新：リースなし・依存なし・アクティブなタスク `i` を、非稼働のスロット `j` に epoch `ep`（`ep = e`）で割り当て、
次の epoch を `e' > e` へ進める。 -/
theorem wfcore_assign {ts : List TCore} {ss : List SCore} {m e : Nat} (h : WFCore ts ss m e)
    {i j : Nat} (hi : i < ts.length) (hj : j < ss.length) (hnl : ts[i].lease = none) (hblk : ts[i].blocked = [])
    (hact : isActive ts[i].state = true) (hsl : ss[j].leased = false) {e' : Nat} (he : e < e')
    (ep : fencing_epoch.FencingEpoch) (hep : ep.val = e) :
    WFCore (ts.set i ⟨ts[i].key, ts[i].linked, ts[i].blocked, .Assigned, ts[i].pr, some ⟨ss[j].wk, ts[i].key, ep⟩⟩)
      (ss.set j ⟨ss[j].wk, true, some ts[i].key⟩) m e' := by
  generalize hx : (⟨ts[i].key, ts[i].linked, ts[i].blocked, .Assigned, ts[i].pr,
    some ⟨ss[j].wk, ts[i].key, ep⟩⟩ : TCore) = x
  generalize hy : (⟨ss[j].wk, true, some ts[i].key⟩ : SCore) = y
  have hcurj : ss[j].cur = none := by
    cases hc : ss[j].cur with
    | none => rfl
    | some k =>
      have := (h.slot_to_lease _ (List.getElem_mem hj) k hc).1
      rw [hsl] at this; exact absurd this (by decide)
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [map_set_eq_of hi (by subst hx; rfl)]; exact h.task_keys_nodup
  · rw [map_set_eq_of hj (by subst hy; rfl)]; exact h.worker_keys_nodup
  · simpa using h.slots_le_cap
  · intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · subst hx; simp
    · exact h.assigned_iff_lease _ (List.getElem_mem hk)
  · intro t ht l' hl'
    rcases mem_set_cases ht with rfl | ⟨k, hk, hki, rfl⟩
    · subst hx hy
      simp only [Option.some.injEq] at hl'
      subst hl'
      exact ⟨rfl, _, mem_set_self hj, rfl, rfl, rfl⟩
    · obtain ⟨htk, s, hs, hsw, hsle, hsc⟩ := h.lease_to_slot _ (List.getElem_mem hk) l' hl'
      refine ⟨htk, s, ?_, hsw, hsle, hsc⟩
      obtain ⟨q, hq, rfl⟩ := List.mem_iff_getElem.mp hs
      have hqj : q ≠ j := by rintro rfl; rw [hsl] at hsle; exact absurd hsle (by decide)
      exact mem_set_of_ne hq hqj
  · intro s hs k hk
    rcases mem_set_cases hs with rfl | ⟨q, hq, hqj, rfl⟩
    · subst hy
      simp only [Option.some.injEq] at hk
      subst hk
      exact ⟨rfl, x, mem_set_self hi, by subst hx; rfl, _, by subst hx; rfl, rfl⟩
    · obtain ⟨hle, t, ht, htk, l', hl', hw'⟩ := h.slot_to_lease _ (List.getElem_mem hq) k hk
      refine ⟨hle, t, ?_, htk, l', hl', hw'⟩
      obtain ⟨r, hr, rfl⟩ := List.mem_iff_getElem.mp ht
      have hri : r ≠ i := by rintro rfl; rw [hnl] at hl'; exact absurd hl' (by simp)
      exact mem_set_of_ne hr hri
  · intro s hs hle
    rcases mem_set_cases hs with rfl | ⟨q, hq, _, rfl⟩
    · subst hy; rfl
    · exact h.leased_has_task _ (List.getElem_mem hq) hle
  · intro t ht l' hl'
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · subst hx; simp only [Option.some.injEq] at hl'; subst hl'; simp only; omega
    · have := h.epochs_lt_next _ (List.getElem_mem hk) l' hl'; omega
  · have hperm := filterMap_set_some_perm ts (·.lease) i hi hnl x ⟨ss[j].wk, ts[i].key, ep⟩ (by subst hx; rfl)
    rw [(hperm.map (·.epoch)).nodup_iff, List.map_cons, List.nodup_cons]
    refine ⟨?_, h.epochs_nodup⟩
    intro hmem
    obtain ⟨l', hl', hle⟩ := List.mem_map.mp hmem
    obtain ⟨t, ht, htl⟩ := List.mem_filterMap.mp hl'
    have := h.epochs_lt_next t ht l' htl
    rw [hle, hep] at this
    exact Nat.lt_irrefl _ this
  · intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · subst hx; exact h.linked_sorted ts[i] (List.getElem_mem hi)
    · exact h.linked_sorted _ (List.getElem_mem hk)
  · intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · subst hx; exact h.blocked_sorted ts[i] (List.getElem_mem hi)
    · exact h.blocked_sorted _ (List.getElem_mem hk)
  · intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · subst hx; exact h.blocked_disj_linked ts[i] (List.getElem_mem hi)
    · exact h.blocked_disj_linked _ (List.getElem_mem hk)
  · intro t ht ha
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · subst hx; exact hblk
    · exact h.assigned_unblocked _ (List.getElem_mem hk) ha
  · subst hx
    refine pairwise_set_of h.issue_disjoint ?_ ?_
    · intro k hk hi' _ hP _ hb; exact hP hact hb
    · intro k hk hi' _ hP ha _; exact hP ha hact
  · subst hx
    refine pairwise_set_of h.pr_unique ?_ ?_
    · intro k hk hi' _ hP _ hb n hn; exact hP hact hb n hn
    · intro k hk hi' _ hP ha _ n hn; exact hP ha hact n hn

/-- 新しいタスクの追加（リースなし・未割当）。 -/
theorem wfcore_push {ts : List TCore} {ss : List SCore} {m e : Nat} (h : WFCore ts ss m e) (x : TCore)
    (hk : ∀ t ∈ ts, t.key ≠ x.key) (hl : x.lease = none) (hs : x.state ≠ .Assigned)
    (hls : SortedNodup x.linked) (hbs : SortedNodup x.blocked) (hbd : x.blocked.Disjoint x.linked)
    (hdis : ∀ t ∈ ts, isActive t.state = true → isActive x.state = true → t.linked.Disjoint x.linked)
    (hpr : ∀ t ∈ ts, isActive t.state = true → isActive x.state = true →
      ∀ n, t.pr = some n → x.pr ≠ some n) :
    WFCore (ts ++ [x]) ss m e := by
  have mem : ∀ t ∈ ts ++ [x], t ∈ ts ∨ t = x := by
    intro t ht; simpa using ht
  refine ⟨?_, h.worker_keys_nodup, h.slots_le_cap, ?_, ?_, ?_, h.leased_has_task, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [List.map_append, List.nodup_append]
    refine ⟨h.task_keys_nodup, by simp, ?_⟩
    intro a ha b hb
    simp only [List.map_cons, List.map_nil, List.mem_singleton] at hb
    obtain ⟨t, ht, rfl⟩ := List.mem_map.mp ha
    rw [hb]; exact hk t ht
  · intro t ht
    rcases mem t ht with ht | rfl
    · exact h.assigned_iff_lease t ht
    · simp [hl, hs]
  · intro t ht l' hl'
    rcases mem t ht with ht | rfl
    · exact h.lease_to_slot t ht l' hl'
    · simp [hl] at hl'
  · intro s hs k hk
    obtain ⟨hle, t, ht, rest⟩ := h.slot_to_lease s hs k hk
    exact ⟨hle, t, List.mem_append_left _ ht, rest⟩
  · intro t ht l' hl'
    rcases mem t ht with ht | rfl
    · exact h.epochs_lt_next t ht l' hl'
    · simp [hl] at hl'
  · simpa [List.filterMap_append, hl] using h.epochs_nodup
  · intro t ht; rcases mem t ht with ht | rfl
    · exact h.linked_sorted t ht
    · exact hls
  · intro t ht; rcases mem t ht with ht | rfl
    · exact h.blocked_sorted t ht
    · exact hbs
  · intro t ht; rcases mem t ht with ht | rfl
    · exact h.blocked_disj_linked t ht
    · exact hbd
  · intro t ht ha; rcases mem t ht with ht | rfl
    · exact h.assigned_unblocked t ht ha
    · exact absurd ha hs
  · rw [List.pairwise_append]
    refine ⟨h.issue_disjoint, by simp, ?_⟩
    intro a ha b hb
    simp only [List.mem_singleton] at hb
    subst hb
    exact hdis a ha
  · rw [List.pairwise_append]
    refine ⟨h.pr_unique, by simp, ?_⟩
    intro a ha b hb
    simp only [List.mem_singleton] at hb
    subst hb
    exact hpr a ha

/-- 非稼働・担当なしのスロットの追加。 -/
theorem wfcore_push_slot {ts : List TCore} {ss : List SCore} {m e : Nat} (h : WFCore ts ss m e)
    (w : worker_key.WorkerKey) (hw : ∀ s ∈ ss, s.wk ≠ w) (hlen : ss.length + 1 ≤ m) :
    WFCore ts (ss ++ [⟨w, false, none⟩]) m e := by
  refine ⟨h.task_keys_nodup, ?_, by simpa using hlen, h.assigned_iff_lease, ?_, ?_, ?_, h.epochs_lt_next,
    h.epochs_nodup, h.linked_sorted, h.blocked_sorted, h.blocked_disj_linked, h.assigned_unblocked,
    h.issue_disjoint, h.pr_unique⟩
  · rw [List.map_append, List.nodup_append]
    refine ⟨h.worker_keys_nodup, by simp, ?_⟩
    intro a ha b hb
    simp only [List.map_cons, List.map_nil, List.mem_singleton] at hb
    obtain ⟨s, hs, rfl⟩ := List.mem_map.mp ha
    rw [hb]; exact hw s hs
  · intro t ht l hl
    obtain ⟨htk, s, hs, rest⟩ := h.lease_to_slot t ht l hl
    exact ⟨htk, s, List.mem_append_left _ hs, rest⟩
  · intro s hs k hk
    rcases List.mem_append.mp hs with hs | hs
    · exact h.slot_to_lease s hs k hk
    · simp only [List.mem_singleton] at hs; subst hs; simp at hk
  · intro s hs hle
    rcases List.mem_append.mp hs with hs | hs
    · exact h.leased_has_task s hs hle
    · simp only [List.mem_singleton] at hs; subst hs; simp at hle

/-- スロット列の入れ替え（部分集合で、稼働スロットをすべて含み、ワーカーが重複せず、上限内）。 -/
theorem wfcore_reslot {ts : List TCore} {ss ss' : List SCore} {m m' e : Nat} (h : WFCore ts ss m e)
    (hmem : ∀ s ∈ ss', s ∈ ss) (hnd : (ss'.map (·.wk)).Nodup) (hleased : ∀ s ∈ ss, s.leased = true → s ∈ ss')
    (hlen : ss'.length ≤ m') : WFCore ts ss' m' e := by
  refine ⟨h.task_keys_nodup, hnd, hlen, h.assigned_iff_lease, ?_, ?_, ?_, h.epochs_lt_next,
    h.epochs_nodup, h.linked_sorted, h.blocked_sorted, h.blocked_disj_linked, h.assigned_unblocked,
    h.issue_disjoint, h.pr_unique⟩
  · intro t ht l hl
    obtain ⟨htk, s, hs, hsw, hsle, hsc⟩ := h.lease_to_slot t ht l hl
    exact ⟨htk, s, hleased s hs hsle, hsw, hsle, hsc⟩
  · intro s hs k hk
    exact h.slot_to_lease s (hmem s hs) k hk
  · intro s hs hle
    exact h.leased_has_task s (hmem s hs) hle

/-- タスク 1 件の一般の更新：キーとリースを保ち、割当の有無を変えず、Issue 列と PR が他のアクティブなタスクと
衝突しなければ保たれる（観測によるメタデータ更新と依存同期に使う）。 -/
theorem wfcore_set_task {ts : List TCore} {ss : List SCore} {m e : Nat} (h : WFCore ts ss m e) {i : Nat}
    (hi : i < ts.length) {x : TCore} (hk : x.key = ts[i].key) (hl : x.lease = ts[i].lease)
    (hA : x.state = .Assigned ↔ ts[i].state = .Assigned) (hls : SortedNodup x.linked)
    (hbs : SortedNodup x.blocked) (hbd : x.blocked.Disjoint x.linked) (hun : x.state = .Assigned → x.blocked = [])
    (hdis : ∀ k (hk : k < ts.length), k ≠ i → isActive ts[k].state = true → isActive x.state = true →
      ts[k].linked.Disjoint x.linked)
    (hpr : ∀ k (hk : k < ts.length), k ≠ i → isActive ts[k].state = true → isActive x.state = true →
      ∀ n, x.pr = some n → ts[k].pr ≠ some n) :
    WFCore (ts.set i x) ss m e := by
  have mem : ∀ t ∈ ts.set i x, t = x ∨ t ∈ ts := by
    intro t ht
    rcases mem_set_cases ht with rfl | ⟨k, hk, _, rfl⟩
    · exact Or.inl rfl
    · exact Or.inr (List.getElem_mem hk)
  have hti := List.getElem_mem hi
  refine ⟨?_, h.worker_keys_nodup, h.slots_le_cap, ?_, ?_, ?_, h.leased_has_task, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [map_set_eq_of hi hk]; exact h.task_keys_nodup
  · intro t ht
    rcases mem t ht with rfl | ht0
    · rw [hA, hl]; exact h.assigned_iff_lease _ hti
    · exact h.assigned_iff_lease t ht0
  · intro t ht l hl'
    rcases mem t ht with rfl | ht0
    · rw [hl] at hl'; rw [hk]; exact h.lease_to_slot _ hti l hl'
    · exact h.lease_to_slot t ht0 l hl'
  · intro s hs k hk'
    obtain ⟨hle, t0, ht0, hk0, l, hl0, hw0⟩ := h.slot_to_lease s hs k hk'
    refine ⟨hle, ?_⟩
    obtain ⟨j, hj, rfl⟩ := List.mem_iff_getElem.mp ht0
    by_cases hji : j = i
    · subst hji
      exact ⟨x, mem_set_self hi, by rw [hk, hk0], l, by rw [hl, hl0], hw0⟩
    · exact ⟨ts[j], mem_set_of_ne hj hji, hk0, l, hl0, hw0⟩
  · intro t ht l hl'
    rcases mem t ht with rfl | ht0
    · rw [hl] at hl'; exact h.epochs_lt_next _ hti l hl'
    · exact h.epochs_lt_next t ht0 l hl'
  · have : (ts.set i x).filterMap (·.lease) = ts.filterMap (·.lease) :=
      filterMap_eq_of_map_eq (map_set_eq_of hi hl)
    rw [this]; exact h.epochs_nodup
  · intro t ht; rcases mem t ht with rfl | ht0
    · exact hls
    · exact h.linked_sorted t ht0
  · intro t ht; rcases mem t ht with rfl | ht0
    · exact hbs
    · exact h.blocked_sorted t ht0
  · intro t ht; rcases mem t ht with rfl | ht0
    · exact hbd
    · exact h.blocked_disj_linked t ht0
  · intro t ht ha; rcases mem t ht with rfl | ht0
    · exact hun ha
    · exact h.assigned_unblocked t ht0 ha
  · refine pairwise_set_of h.issue_disjoint ?_ ?_
    · intro k hk' _ hki _ ha hb; exact (hdis k hk' hki hb ha).symm
    · intro k hk' _ hki _ ha hb; exact hdis k hk' hki ha hb
  · refine pairwise_set_of h.pr_unique ?_ ?_
    · intro k hk' _ hki _ ha hb n hn; exact hpr k hk' hki hb ha n hn
    · intro k hk' _ hki _ ha hb n hn hx; exact hpr k hk' hki ha hb n hx hn

end WorkstealDomainProofs
