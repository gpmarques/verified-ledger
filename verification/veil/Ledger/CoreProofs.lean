import Ledger.LedgerCore

open Aeneas Aeneas.Std Result
open ledger_core

namespace Ledger.Core

private theorem spec_returns {m : Result α} {p : α → Prop} (h : m ⦃ p ⦄) :
    ∃ x, m = ok x ∧ p x := by
  cases m using Result.cases <;> simp_all

private theorem contains_loop_spec (record : AccountRecord) (opId : U64) (i : Usize) :
    contains_op_id_loop record opId i = ok (decide (opId ∈ record.applied_ops.val.drop i.val)) := by
  unfold contains_op_id_loop
  rw [loop.eq_1]
  unfold contains_op_id_loop.body
  by_cases h : i < record.applied_ops.len
  · have hi : i.val < record.applied_ops.val.length := by scalar_tac
    have hindex := alloc.vec.Vec.index_usize_spec record.applied_ops i hi
    rw [List.drop_eq_getElem_cons hi, ite_eq_left h, alloc.vec.Vec.index_slice_index]
    obtain ⟨x, heq, hx⟩ := spec_returns hindex
    rw [heq, bind_ok, hx]
    by_cases hx : record.applied_ops.val[i.val] = opId
    · simp [hx]
    · have hadd := Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac)
      obtain ⟨j, heq, hj⟩ := spec_returns hadd
      simp only [ite_eq_right hx, heq, bind_ok]
      change contains_op_id_loop record opId j = _
      rw [contains_loop_spec record opId j, hj]
      simp only [List.mem_cons, Ne.symm hx, false_or]
      rfl
  · have hi : record.applied_ops.val.length ≤ i.val := by scalar_tac
    simp [h, List.drop_eq_nil_of_le hi]
termination_by record.applied_ops.val.length - i.val
decreasing_by scalar_tac

private theorem contains_spec (record : AccountRecord) (opId : U64) :
    contains_op_id record opId = ok (decide (opId ∈ record.applied_ops.val)) := by
  simpa [contains_op_id] using contains_loop_spec record opId 0#usize

def delta : Op → Int
  | .Deposit amount => amount.val
  | .Withdraw amount => -(amount.val : Int)

def validWrite (record : AccountRecord) (op : Op) : Prop :=
  delta op ≠ 0 ∧ 0 ≤ (record.balance.val : Int) + delta op ∧
    (record.balance.val : Int) + delta op ≤ U64.max ∧ record.version.val < U64.max

private theorem clone_ids (ids : alloc.vec.Vec U64) :
    alloc.vec.CloneVec.clone core.clone.CloneU64 ids = ok ids := by
  obtain ⟨s, hs, rfl⟩ := spec_returns (Slice.clone_spec (s := ids.slice)
    (clone := core.clone.CloneU64.clone) (fun _ _ => rfl))
  simp [alloc.vec.CloneVec.clone, hs]

/-- Total correctness of the extracted planner, including duplicate priority and the write update. -/
theorem plan_spec (record : AccountRecord) (opId : U64) (op : Op)
    (room : record.applied_ops.val.length < Usize.max) :
    ∃ decision, plan record opId op = ok decision ∧
      match decision with
      | .AlreadyApplied => opId ∈ record.applied_ops.val
      | .Reject _ => opId ∉ record.applied_ops.val ∧ ¬validWrite record op
      | .Write next =>
        opId ∉ record.applied_ops.val ∧ validWrite record op ∧
        (next.balance.val : Int) = (record.balance.val : Int) + delta op ∧
        next.version.val = record.version.val + 1 ∧
        next.applied_ops.val = record.applied_ops.val ++ [opId] := by
  unfold plan
  rw [contains_spec, bind_ok]
  by_cases dup : opId ∈ record.applied_ops.val
  · simp [dup]
  simp only [decide_eq_false dup, Bool.false_eq_true, ↓reduceIte]
  have one : (1#u64 : U64).val = 1 := rfl
  have balanceBound : record.balance.val ≤ U64.max := by scalar_tac
  obtain ⟨ids, hpush, hids⟩ := spec_returns (alloc.vec.Vec.push_spec record.applied_ops opId room)
  cases op <;> dsimp only
  case Deposit amount =>
    split
    · exact ⟨_, rfl, by simp [dup, validWrite, delta]⟩
    · rename_i hn
      have hnonzero : amount.val ≠ 0 := fun h => hn (UScalar.eq_of_val_eq h)
      have hb := U64.checked_add_bv_spec record.balance amount
      cases ha : U64.checked_add record.balance amount with
      | none =>
        simp only [ha, lift, bind_ok] at hb ⊢
        exact ⟨_, rfl, dup, by simp [validWrite, delta]; omega⟩
      | some balance =>
        have hv := U64.checked_add_bv_spec record.version 1#u64
        cases he : U64.checked_add record.version 1#u64 <;>
          simp only [ha, he, lift, bind_ok, clone_ids, hpush, one] at hb hv ⊢ <;>
          refine ⟨_, rfl, dup, ?_⟩ <;>
          simp [validWrite, delta, hids] <;> omega
  case Withdraw amount =>
    split
    · exact ⟨_, rfl, by simp [dup, validWrite, delta]⟩
    · rename_i hn
      have hnonzero : amount.val ≠ 0 := fun h => hn (UScalar.eq_of_val_eq h)
      have hb := U64.checked_sub_bv_spec record.balance amount
      cases ha : U64.checked_sub record.balance amount with
      | none =>
        simp only [ha, lift, bind_ok] at hb ⊢
        exact ⟨_, rfl, dup, by simp [validWrite, delta]; omega⟩
      | some balance =>
        have hv := U64.checked_add_bv_spec record.version 1#u64
        cases he : U64.checked_add record.version 1#u64 <;>
          simp only [ha, he, lift, bind_ok, clone_ids, hpush, one] at hb hv ⊢ <;>
          refine ⟨_, rfl, dup, ?_⟩ <;>
          simp [validWrite, delta, hids] <;> omega

#print axioms plan_spec

end Ledger.Core
