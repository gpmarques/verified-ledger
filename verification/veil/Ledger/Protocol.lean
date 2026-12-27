import Veil

set_option veil.smt.trust false

veil module Ledger

-- A slot holds one attempt. It can outlive the caller's wait for a reply.
type client
type opId
immutable individual limit : Int
immutable individual initialBalance : Int
-- A3: an ID always names the same operation. A negative delta is a withdrawal.
immutable function delta : opId → Int

individual balance : Int
individual version : Int
relation applied : opId → Bool

relation busy : client → Bool
relation detached : client → Bool
function readOp : client → opId
function readBalance : client → Int
function readVersion : client → Int
relation readApplied : client → Bool

-- Independent observers: add the operation's signed amount and count it once
-- per successful CAS. The assertion in recordCommit prevents a second entry.
individual net : Int
individual commits : Int

#gen_state

assumption [validInitialBalance] 0 ≤ initialBalance ∧ initialBalance ≤ limit
assumption [validAmountRange] ∀ id, -limit ≤ delta id ∧ delta id ≤ limit

after_init {
  balance := initialBalance
  version := 0
  applied O := false
  busy C := false
  detached C := false
  net := 0
  commits := 0
}

action read (c : client) (id : opId) {
  require ¬ busy c
  readOp c := id
  readBalance c := balance
  readVersion c := version
  readApplied c := applied id
  detached c := false
  busy c := true
}

ghost relation validWrite (c : client) :=
  delta (readOp c) ≠ 0 ∧ 0 ≤ readBalance c + delta (readOp c) ∧
  readBalance c + delta (readOp c) ≤ limit ∧ readVersion c < limit

ghost relation canCAS (c : client) := busy c ∧ ¬ readApplied c ∧ validWrite c

action alreadyApplied (c : client) {
  require busy c ∧ readApplied c
  assert applied (readOp c)
  busy c := false
}

action reject (c : client) {
  require busy c ∧ ¬ readApplied c ∧ ¬ validWrite c
  busy c := false
}

-- A timed-out request can drop or stay in its slot for late delivery. A retry
-- can read into another slot while the old request remains in flight.
action timeoutBeforeCommit (c : client) (keepRequest : Bool) {
  require canCAS c ∧ ¬ detached c
  if keepRequest then
    detached c := true
  else
    busy c := false
}

procedure recordCommit (c : client) {
  let id := readOp c
  let change := delta id
  assert ¬ applied id
  balance := readBalance c + change
  version := readVersion c + 1
  applied id := true
  net := net + change
  commits := commits + 1
  busy c := false
}

action casCommit (c : client) {
  require canCAS c ∧ readVersion c = version ∧ ¬ detached c
  recordCommit c
}

action casCommitLostReply (c : client) {
  require canCAS c ∧ readVersion c = version
  recordCommit c
}

action casConflict (c : client) {
  require canCAS c ∧ readVersion c ≠ version
  busy c := false
}

safety [noWrap] 0 ≤ balance ∧ balance ≤ limit ∧ 0 ≤ version ∧ version ≤ limit
safety [oneVersionPerCommit] version = commits
safety [exactBalance] balance = initialBalance + net

invariant [readNotAhead] busy C → 0 ≤ readVersion C ∧ readVersion C ≤ version
invariant [currentSnapshot] busy C ∧ readVersion C = version →
  readBalance C = balance ∧ readApplied C = applied (readOp C)
invariant [appliedStaysVisible] busy C ∧ readApplied C → applied (readOp C)

#gen_spec

#check_invariants
#gen_theorems

#model_check interpreted { client := Fin 2, opId := Fin 4 }
  { limit := 2, initialBalance := 1,
    delta := fun id => if id = 0 then 1 else if id = 1 then -1 else if id = 2 then 0 else 1 }
  (sequential := true)

sat trace [depositCommits] {
  read
  casCommit
  assert (version = 1 ∧ initialBalance < balance)
}

sat trace [withdrawCommits] {
  read
  casCommit
  assert (version = 1 ∧ balance < initialBalance)
}

sat trace [staleCASConflicts] {
  read
  read
  assert (∃ c d, busy c ∧ busy d ∧ readOp c ≠ readOp d)
  casCommit
  casConflict
  assert (version = 1)
}

sat trace [lostReplyDeduplicates] {
  read
  casCommitLostReply
  read
  alreadyApplied
  assert (version = 1)
}

sat trace [lateCASCommits] {
  read
  timeoutBeforeCommit
  assert (∃ c, busy c ∧ detached c)
  read
  assert (∃ c d, detached c ∧ busy c ∧ busy d ∧ readOp c = readOp d)
  casCommitLostReply
  assert (∃ c d, detached c ∧ ¬ busy c ∧ busy d ∧ readVersion d = 0 ∧
    version = 1 ∧ applied (readOp c) ∧ readOp d = readOp c)
  casConflict
  assert (∃ c d, detached c ∧ ¬ busy c ∧ ¬ detached d ∧ ¬ busy d ∧ version = 1)
  read
  assert (∃ c d, detached c ∧ busy d ∧ readApplied d ∧
    readVersion d = version ∧ readOp d = readOp c)
  alreadyApplied
  assert (version = 1 ∧ ∃ id, applied id)
}

sat trace [rejectsWithoutWriting] {
  read
  reject
  assert (version = 0 ∧ balance = initialBalance)
}

-- Deliberately false: no commit can raise the version above zero.
/-- error: Counterexample found -/
#guard_msgs (substring := true) in
unsat trace [versionNeverIncreases] {
  read
  casCommit
  assert (version > 0)
}

end Ledger
