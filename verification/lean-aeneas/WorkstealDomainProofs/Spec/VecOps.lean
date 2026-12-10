import WorkstealDomain

/-! `Vec` の添字読み取り・可変借用を直線的な `List.set` に正規化する等式。

抽出コードは同じ要素への `index_mut` を連鎖させるため、戻り関数を変数のまま残すと項が膨れる。
境界が分かっている場合はこれらの等式で `ok` に書き換えてから推論する。 -/

open Aeneas Aeneas.Std Result

namespace WorkstealDomainProofs

theorem vec_slice_getElem? {α : Type} (v : alloc.vec.Vec α) (i : Usize) (h : i.val < v.val.length) :
    (v.slice.val)[i.val]? = some v.val[i.val] := List.getElem?_eq_getElem h

theorem vec_index_eq {α : Type} (v : alloc.vec.Vec α) (i : Usize) (h : i.val < v.val.length) :
    alloc.vec.Vec.index (core.slice.index.SliceIndexUsizeSlice α) v i = ok (v.val[i.val]) := by
  simp [alloc.vec.Vec.index, Slice.index_usize, vec_slice_getElem? v i h]

theorem vec_index_mut_eq {α : Type} (v : alloc.vec.Vec α) (i : Usize) (h : i.val < v.val.length) :
    alloc.vec.Vec.index_mut (core.slice.index.SliceIndexUsizeSlice α) v i = ok (v.val[i.val], v.set i) := by
  simp [alloc.vec.Vec.index_mut, Slice.index_mut_usize, Slice.index_usize, vec_slice_getElem? v i h]
  simp only [Functor.map, bind_ok]
  rfl

theorem vec_set_length {α : Type} (v : alloc.vec.Vec α) (i : Usize) (x : α) :
    (v.set i x).val.length = v.val.length := by
  simp [alloc.vec.Vec.set_val_eq]

end WorkstealDomainProofs
