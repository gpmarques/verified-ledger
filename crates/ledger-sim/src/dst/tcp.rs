use crate::signed;
use ledger_client::{
    ApplyOutcome, CasResult, ClientError, Config, LedgerClient, LedgerStore, StoreError,
};
use ledger_core::{AccountRecord, Op};
use std::collections::HashSet;
use std::fmt::{self, Write};
use std::future::pending;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use turmoil::net::{TcpListener, TcpStream};

pub(super) const SLOTS: usize = 3;
const ADDRESS: (&str, u16) = ("store", 9000);
pub(super) const TIMEOUT: Duration = Duration::from_millis(50);

pub(super) fn snapshot(record: &AccountRecord) -> String {
    let mut line = format!("{} {}", record.balance, record.version);
    for id in &record.applied_ops {
        write!(line, " {id}").unwrap();
    }
    line
}

fn read_record<'a>(mut words: impl Iterator<Item = &'a str>) -> AccountRecord {
    AccountRecord {
        balance: words.next().unwrap().parse().unwrap(),
        version: words.next().unwrap().parse().unwrap(),
        applied_ops: words.map(|id| id.parse().unwrap()).collect(),
    }
}

#[derive(Debug)]
pub(super) struct Event {
    pub slot: usize,
    pub tag: &'static str,
    pub fields: String,
}

#[derive(Default)]
struct Race {
    contender_arrived: Notify,
    winner_finished: Notify,
}

pub(super) struct Node {
    pub record: Mutex<AccountRecord>,
    pub trace: Mutex<Vec<Event>>,
    pub ops: [Op; 9],
    pub stall_get: Option<usize>,
    pub stalled: Notify,
    pub requests: AtomicUsize,
    dropped_slots: Mutex<HashSet<usize>>,
    race: Race,
}

impl Node {
    pub fn new(initial: u64, ops: [Op; 9]) -> Self {
        Self {
            record: Mutex::new(AccountRecord::new(initial)),
            trace: Mutex::default(),
            ops,
            stall_get: None,
            stalled: Notify::new(),
            requests: AtomicUsize::new(0),
            dropped_slots: Mutex::default(),
            race: Race::default(),
        }
    }

    pub(super) fn event(&self, slot: usize, tag: &'static str, fields: impl fmt::Display) {
        self.trace.lock().unwrap().push(Event {
            slot,
            tag,
            fields: fields.to_string(),
        });
    }

    pub async fn serve(self: Arc<Self>) -> turmoil::Result {
        let listener = TcpListener::bind(("0.0.0.0", ADDRESS.1)).await?;
        let mut handlers = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                incoming = listener.accept() => {
                    let (stream, _) = incoming?;
                    handlers.spawn(self.clone().handle(stream));
                }
                Some(result) = handlers.join_next() => result??,
            }
        }
    }

    async fn handle(self: Arc<Self>, stream: TcpStream) -> std::io::Result<()> {
        let mut wire = BufReader::new(stream);
        let mut line = String::new();
        wire.read_line(&mut line).await?;
        self.requests.fetch_add(1, Relaxed);
        let mut words = line.split_whitespace();
        let request = words.next().unwrap();
        let slot = words.next().unwrap().parse::<usize>().unwrap();
        let reply = match request {
            "get" => {
                if self.stall_get == Some(slot) {
                    // Stop before the read linearizes, so the monitor sees no read.
                    self.stalled.notify_one();
                    sleep(TIMEOUT * 2).await;
                    return Ok(());
                }
                let record = self.record.lock().unwrap();
                let id = words.next().unwrap().parse::<usize>().unwrap();
                assert_eq!(id, slot / SLOTS);
                let reply = snapshot(&record);
                self.event(slot, "read", format_args!("{id} {reply}"));
                reply
            }
            "cas" => {
                let expected = words.next().unwrap().parse().unwrap();
                let fault = words.next().unwrap();
                let next = read_record(words);
                match fault {
                    // Discard the RPC before it reaches the atomic compare-and-set.
                    "drop" | "cancel-drop" => {
                        if fault == "drop" {
                            assert!(self.dropped_slots.lock().unwrap().insert(slot));
                        } else {
                            self.event(slot, "drop", "");
                            self.stalled.notify_one();
                        }
                        sleep(TIMEOUT * 2).await;
                        return Ok(());
                    }
                    // Wait until both contenders have sent their CAS.
                    "win" | "late" | "cancel-late" => {
                        if fault == "cancel-late" {
                            self.stalled.notify_one();
                        }
                        self.race.contender_arrived.notified().await;
                    }
                    "lose" | "overlap" => {
                        self.race.contender_arrived.notify_one();
                        self.race.winner_finished.notified().await;
                    }
                    "normal" | "lost" | "cancel-lost" => (),
                    _ => panic!("unknown fault {fault}"),
                }
                let lost = matches!(fault, "lost" | "late" | "cancel-lost" | "cancel-late");
                let tag = self.cas(slot, expected, next, lost);
                if matches!(fault, "win" | "late" | "cancel-late") {
                    self.race.winner_finished.notify_one();
                }
                if lost {
                    if fault == "cancel-lost" {
                        self.stalled.notify_one();
                    }
                    // Keep TCP open long enough for the caller's deadline to fire.
                    sleep(TIMEOUT * 2).await;
                    return Ok(());
                }
                tag.to_owned()
            }
            _ => panic!("unknown request {request}"),
        };
        wire.write_all(format!("{reply}\n").as_bytes()).await?;
        Ok(())
    }

    fn cas(&self, slot: usize, expected: u64, next: AccountRecord, lost: bool) -> &'static str {
        let mut record = self.record.lock().unwrap();
        let tag = if record.version != expected {
            "conflict"
        } else {
            // Check P1–P3 independently of the planner and Lean, before publishing the write.
            let id = slot / SLOTS;
            assert_eq!(
                i128::from(next.balance),
                i128::from(record.balance) + signed(self.ops[id])
            );
            assert_eq!(Some(next.version), record.version.checked_add(1));
            assert_eq!(
                next.applied_ops.strip_suffix(&[id as u64]),
                Some(record.applied_ops.as_slice())
            );
            assert!(!record.applied_ops.contains(&(id as u64)));
            *record = next;
            if lost {
                "lost"
            } else {
                "commit"
            }
        };
        self.event(slot, tag, format_args!("{expected} {}", snapshot(&record)));
        tag
    }
}

struct TcpStore<'a> {
    node: &'a Node,
    fault_id: usize,
    slot: &'a AtomicUsize,
    faults: &'a [&'static str],
}

impl TcpStore<'_> {
    async fn rpc(&self, request: String) -> Result<String, StoreError> {
        timeout(TIMEOUT, async {
            let mut wire = BufReader::new(TcpStream::connect(ADDRESS).await.unwrap());
            wire.write_all(request.as_bytes()).await.unwrap();
            let mut reply = String::new();
            assert_ne!(
                wire.read_line(&mut reply).await.unwrap(),
                0,
                "missing reply to {request}"
            );
            reply
        })
        .await
        .map_err(|_| StoreError::Timeout)
    }
}

impl LedgerStore for TcpStore<'_> {
    async fn get(&self) -> Result<AccountRecord, StoreError> {
        let slot = self.slot.fetch_add(1, Relaxed);
        let reply = self.rpc(format!("get {slot} {}\n", slot / SLOTS)).await?;
        Ok(read_record(reply.split_whitespace()))
    }

    async fn cas(
        &self,
        expected_version: u64,
        next: AccountRecord,
    ) -> Result<CasResult, StoreError> {
        let slot = self.slot.load(Relaxed) - 1;
        let fault = if slot / SLOTS == self.fault_id {
            self.faults.get(slot % SLOTS).copied().unwrap_or("normal")
        } else {
            "normal"
        };
        if fault == "cancel-before-send" {
            self.node.stalled.notify_one();
            return pending().await;
        }
        let reply = self
            .rpc(format!(
                "cas {slot} {expected_version} {fault} {}\n",
                snapshot(&next)
            ))
            .await;
        match reply.as_deref() {
            Ok("commit\n") => Ok(CasResult::Applied),
            Ok("conflict\n") => Ok(CasResult::Conflict),
            Err(StoreError::Timeout) => {
                match fault {
                    "drop" => {
                        assert!(
                            self.node.dropped_slots.lock().unwrap().remove(&slot),
                            "CAS timed out before the server dropped slot {slot}"
                        );
                        self.node.event(slot, "drop", "");
                    }
                    "late" => self.node.event(slot, "late", ""),
                    "lost" => (), // The server already recorded the commit.
                    _ => panic!("unexpected CAS timeout in slot {slot}"),
                }
                Err(StoreError::Timeout)
            }
            Ok(reply) => panic!("unexpected reply: {reply}"),
        }
    }
}

pub(super) async fn apply(
    node: &Node,
    id: usize,
    start: usize,
    attempts: usize,
    faults: &[&'static str],
) -> Result<ApplyOutcome, ClientError> {
    let slot = AtomicUsize::new(id * SLOTS + start);
    let client = client(node, id, &slot, attempts, faults);
    observe_apply(node, &client, &slot, id).await
}

pub(super) fn client<'a>(
    node: &'a Node,
    fault_id: usize,
    slot: &'a AtomicUsize,
    attempts: usize,
    faults: &'a [&'static str],
) -> LedgerClient<impl LedgerStore + 'a> {
    LedgerClient::new(
        TcpStore {
            node,
            fault_id,
            slot,
            faults,
        },
        Config::new(attempts).unwrap(),
    )
}

pub(super) async fn observe_apply(
    node: &Node,
    client: &LedgerClient<impl LedgerStore>,
    slot: &AtomicUsize,
    id: usize,
) -> Result<ApplyOutcome, ClientError> {
    let result = client.apply(id as u64, node.ops[id]).await;
    let slot = slot.load(Relaxed) - 1;
    assert_eq!(slot / SLOTS, id, "call exceeded its monitored slots");
    let check_snapshot = |tag, reported, message| {
        let events = node.trace.lock().unwrap();
        let event = events
            .iter()
            .find(|e| e.slot == slot && e.tag == tag)
            .unwrap_or_else(|| panic!("missing {tag} snapshot for slot {slot}"));
        let record = read_record(event.fields.split_whitespace().skip(1));
        assert_eq!(
            reported,
            (record.balance, record.version),
            "{message} for slot {slot}"
        );
    };
    match result {
        Ok(ApplyOutcome::Applied {
            new_balance,
            version,
        }) => check_snapshot(
            "commit",
            (new_balance, version),
            "Applied must return the commit snapshot",
        ),
        Ok(ApplyOutcome::AlreadyApplied {
            current_balance,
            version,
        }) => {
            check_snapshot(
                "read",
                (current_balance, version),
                "AlreadyApplied must return the read snapshot",
            );
            node.event(slot, "already", "");
        }
        Ok(ApplyOutcome::Rejected(_)) => node.event(slot, "reject", ""),
        Err(_) => (),
    }
    result
}
