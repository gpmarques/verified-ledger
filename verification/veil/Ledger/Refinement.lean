import Ledger.CoreProofs
import Ledger.Protocol

open Aeneas.Std Result
open ledger_core

namespace Ledger.Core

abbrev ModelState (Client : Type) := Ledger.State (Ledger.FieldAbstractType Client U64)

def recordMatches (record : AccountRecord) (s : ModelState Client) : Prop :=
  s.balance = record.balance.val ∧ s.version = record.version.val ∧
    ∀ x, s.applied x = true ↔ x ∈ record.applied_ops.val

/-- A busy, attached slot with a current snapshot. The store has not changed since the read. -/
structure SnapshotMatches (record : AccountRecord) (opId : U64) (op : Op) (c : Client)
    (t : Ledger.Theory Client U64) (s : ModelState Client) : Prop where
  store : recordMatches record s
  limit : t.limit = U64.max
  delta : t.delta opId = Core.delta op
  busy : s.busy c = true
  attached : s.detached c = false
  readOp : s.readOp c = opId
  readBalance : s.readBalance c = s.balance
  readVersion : s.readVersion c = s.version
  readApplied : s.readApplied c = s.applied opId

variable {Client : Type} [DecidableEq Client] [Inhabited Client]

private theorem validWrite_iff {record : AccountRecord} {opId : U64} {op : Op}
    {c : Client} {t : Ledger.Theory Client U64} {s : ModelState Client}
    (h : SnapshotMatches record opId op c t s) :
    Ledger.validWrite c t s ↔ Core.validWrite record op := by
  change (t.delta (s.readOp c) ≠ 0 ∧ 0 ≤ s.readBalance c + t.delta (s.readOp c) ∧
    s.readBalance c + t.delta (s.readOp c) ≤ t.limit ∧ s.readVersion c < t.limit) ↔ _
  simp [Core.validWrite, h.readOp, h.delta, h.limit, h.readBalance, h.readVersion,
    h.store.1, h.store.2.1]

private theorem enabled_iff {record : AccountRecord} {opId : U64} {op : Op}
    {c : Client} {t : Ledger.Theory Client U64} {s : ModelState Client}
    (h : SnapshotMatches record opId op c t s) :
    (Ledger.alreadyApplied.ext.enabled _ _ Client U64 _ c t s ↔ opId ∈ record.applied_ops.val) ∧
    (Ledger.reject.ext.enabled _ _ Client U64 _ c t s ↔
      opId ∉ record.applied_ops.val ∧ ¬Ledger.validWrite c t s) ∧
    (Ledger.casCommit.ext.enabled _ _ Client U64 _ c t s ↔
      opId ∉ record.applied_ops.val ∧ Ledger.validWrite c t s) := by
  have mem := h.store.2.2 opId
  refine ⟨?_, ?_, ?_⟩
  · change (s.busy c = true ∧ s.readApplied c = true ∧
      (if s.applied (s.readOp c) = true then ¬False else ¬True)) ↔ _
    simp [h.busy, h.readApplied, h.readOp, mem]
  · change (s.busy c = true ∧ ¬s.readApplied c = true ∧ _ ∧ ¬False) ↔ _
    simp only [h.busy, h.readApplied, mem, true_and, not_false_eq_true, and_true]
    unfold Ledger.validWrite
    aesop
  · change (s.busy c = true ∧ ¬s.readApplied c = true ∧
      t.delta (s.readOp c) ≠ 0 ∧ 0 ≤ s.readBalance c + t.delta (s.readOp c) ∧
      s.readBalance c + t.delta (s.readOp c) ≤ t.limit ∧ s.readVersion c < t.limit ∧
      s.readVersion c = s.version ∧ ¬s.detached c = true ∧
      (if ¬s.applied (s.readOp c) = true then ¬False else ¬True)) ↔ _
    have valid : Ledger.validWrite c t s ↔
        t.delta (s.readOp c) ≠ 0 ∧ 0 ≤ s.readBalance c + t.delta (s.readOp c) ∧
        s.readBalance c + t.delta (s.readOp c) ≤ t.limit ∧ s.readVersion c < t.limit := Iff.rfl
    by_cases member : opId ∈ record.applied_ops.val <;>
      simp [valid, h.busy, h.readApplied, h.readVersion, h.attached, h.readOp, mem, member]

private theorem commit_matches {record next : AccountRecord} {opId : U64} {op : Op}
    {c : Client} {t : Ledger.Theory Client U64} {s : ModelState Client}
    (h : SnapshotMatches record opId op c t s)
    (fresh : opId ∉ record.applied_ops.val) (valid : Core.validWrite record op)
    (balance : (next.balance.val : Int) = (record.balance.val : Int) + Core.delta op)
    (version : next.version.val = record.version.val + 1)
    (ids : next.applied_ops.val = record.applied_ops.val ++ [opId]) :
    ∃ s', Ledger.casCommit.ext.tr _ _ Client U64 _ c t s s' ∧ recordMatches next s' := by
  have notApplied : ¬s.applied opId = true := fun a => fresh ((h.store.2.2 opId).mp a)
  have hv : Ledger.validWrite c t s := (validWrite_iff h).mpr valid
  change (t.delta (s.readOp c) ≠ 0 ∧ 0 ≤ s.readBalance c + t.delta (s.readOp c) ∧
    s.readBalance c + t.delta (s.readOp c) ≤ t.limit ∧ s.readVersion c < t.limit) at hv
  refine ⟨?_, ?_, ?_⟩
  rotate_left
  · change (s.busy c = true ∧ ¬s.readApplied c = true ∧
      t.delta (s.readOp c) ≠ 0 ∧ 0 ≤ s.readBalance c + t.delta (s.readOp c) ∧
      s.readBalance c + t.delta (s.readOp c) ≤ t.limit ∧ s.readVersion c < t.limit ∧
      s.readVersion c = s.version ∧ ¬s.detached c = true ∧
      (if ¬s.applied (s.readOp c) = true then _ else ¬True))
    refine ⟨h.busy, h.readApplied ▸ notApplied, hv.1, hv.2.1, hv.2.2.1, hv.2.2.2,
      h.readVersion, by simp [h.attached], ?_⟩
    rw [h.readOp, ite_eq_left notApplied]
  · refine ⟨?_, ?_, fun x => ?_⟩
    · change s.readBalance c + t.delta (s.readOp c) = _
      rw [h.readBalance, h.store.1, h.readOp, h.delta, balance]
    · change s.readVersion c + 1 = _
      rw [h.readVersion, h.store.2.1, version, Int.natCast_add]
      rfl
    · change (if (decide (s.readOp c = x) && true) = true then true else s.applied x) = true ↔ _
      by_cases eq : x = opId
      · simp [h.readOp, eq, ids]
      · simp [h.readOp, eq, Ne.symm eq, ids, h.store.2.2]

/-- Planner outcomes match Veil's generated guards. A write refines its actual commit transition. -/
theorem plan_refines (record : AccountRecord) (opId : U64) (op : Op) (c : Client)
    (t : Ledger.Theory Client U64) (s : ModelState Client)
    (h : SnapshotMatches record opId op c t s) (room : record.applied_ops.val.length < Usize.max) :
    (plan record opId op = ok .AlreadyApplied ↔
      Ledger.alreadyApplied.ext.enabled _ _ Client U64 _ c t s) ∧
    ((∃ reason, plan record opId op = ok (.Reject reason)) ↔
      Ledger.reject.ext.enabled _ _ Client U64 _ c t s) ∧
    ((∃ next, plan record opId op = ok (.Write next)) ↔
      Ledger.casCommit.ext.enabled _ _ Client U64 _ c t s) ∧
    (∀ next, plan record opId op = ok (.Write next) →
      ∃ s', Ledger.casCommit.ext.tr _ _ Client U64 _ c t s s' ∧ recordMatches next s') := by
  obtain ⟨decision, run, post⟩ := plan_spec record opId op room
  obtain ⟨already, reject, write⟩ := enabled_iff h
  rw [run, already, reject, write, validWrite_iff h]
  cases decision with
  | AlreadyApplied => simp_all
  | Reject reason => simp_all
  | Write next =>
    obtain ⟨fresh, valid, balance, version, ids⟩ := post
    simpa [fresh, valid] using commit_matches h fresh valid balance version ids

#print axioms plan_refines

end Ledger.Core
