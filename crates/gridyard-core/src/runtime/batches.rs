// SPDX-License-Identifier: MIT OR Apache-2.0
//! 本机群发启动回执和进程内幂等性。保持每个目标独立的 Net 会话，批号不离开 Core。

use super::*;
use crate::{BroadcastBatch, BroadcastStartResult};
use ring::digest::{Context, Digest, SHA256};
use std::collections::HashSet;

pub(super) enum StartFailure {
    Known(ErrorCode),
    // 命令已经入队但没有可靠回执，不能把它推定为未启动。
    Unknown,
}

impl From<ErrorCode> for StartFailure {
    fn from(code: ErrorCode) -> Self {
        Self::Known(code)
    }
}

impl StartFailure {
    pub(super) fn code(&self) -> ErrorCode {
        match self {
            Self::Known(code) if code.is_canonical() => code.clone(),
            Self::Known(_) => ErrorCode::ProtocolViolation,
            Self::Unknown => ErrorCode::IoError,
        }
    }
}

pub(super) type BatchOutcomes = HashMap<Hex64, Result<SessionId, StartFailure>>;

pub(super) struct BatchLedger {
    // 路径只用于确认同批重试没有换源，避免在批次记录中长期持有绝对路径。
    sources: Digest,
    peers: HashSet<Hex64>,
    outcomes: BatchOutcomes,
}

fn source_key(sources: &[String]) -> Digest {
    let mut context = Context::new(&SHA256);
    for source in sources {
        context.update(&(source.len() as u64).to_le_bytes());
        context.update(source.as_bytes());
    }
    context.finish()
}

// 每批最多十台；保留进程内已知的全部启动结果，容量耗尽时只拒绝新批号。
// 逐出再接收同号会把迟到的「重试」误作新批次，重复发送已启动的文件。
const MAX_BATCHES: usize = 4096;

fn reserve_batch<'a>(
    batches: &'a mut HashMap<String, BatchLedger>,
    batch_id: &str,
    sources: Digest,
    peers: &[Hex64],
) -> Result<&'a mut BatchLedger, CoreError> {
    use std::collections::hash_map::Entry;
    let at_capacity = batches.len() >= MAX_BATCHES;
    match batches.entry(batch_id.to_owned()) {
        Entry::Occupied(entry) => Ok(entry.into_mut()),
        Entry::Vacant(_) if at_capacity => Err(CoreError::new(
            ErrorCode::ProtocolViolation,
            "broadcast batch capacity reached",
        )),
        Entry::Vacant(entry) => Ok(entry.insert(BatchLedger {
            sources,
            peers: peers.iter().copied().collect(),
            outcomes: HashMap::new(),
        })),
    }
}

impl CoreRuntime {
    pub(super) async fn start_batch(&mut self, batch: BroadcastBatch) -> Result<(), CoreError> {
        let peers = batch
            .targets
            .iter()
            .map(|target| dispatch::parse_peer(&target.peer_id))
            .collect::<Result<Vec<_>, _>>()?;
        let key = source_key(&batch.sources);
        let entry = reserve_batch(&mut self.batches, &batch.batch_id, key, &peers)?;
        if entry.sources.as_ref() != key.as_ref()
            || peers.iter().any(|peer| !entry.peers.contains(peer))
        {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "broadcast batch changed",
            ));
        }
        if peers
            .iter()
            .any(|peer| matches!(entry.outcomes.get(peer), Some(Err(StartFailure::Unknown))))
        {
            return Err(CoreError::new(
                ErrorCode::IoError,
                "broadcast start not acknowledged",
            ));
        }
        let pending: Vec<_> = batch
            .targets
            .into_iter()
            .zip(&peers)
            .filter(|(_, peer)| !matches!(entry.outcomes.get(*peer), Some(Ok(_))))
            .collect();

        // CoreRuntime 独占命令队列。重复提交只回放原会话，不再次发起已受理的传输。
        if !pending.is_empty() {
            let (targets, attempted): (Vec<_>, Vec<_>) = pending.into_iter().unzip();
            let mut outcomes = HashMap::new();
            let start = self
                .start_broadcast(targets, batch.sources, Some(&mut outcomes))
                .await;
            let ledger = self.batches.get_mut(&batch.batch_id).ok_or_else(|| {
                CoreError::new(ErrorCode::ProtocolViolation, "missing broadcast batch")
            })?;
            for peer in attempted {
                // 整批源文件检查或会话分配失败时，未提交给 Net 的目标收到同一明确错误。
                let outcome = outcomes.remove(peer).unwrap_or_else(|| {
                    Err(match &start {
                        Err(err) => StartFailure::Known(err.code.clone()),
                        Ok(()) => StartFailure::Unknown,
                    })
                });
                ledger.outcomes.insert(*peer, outcome);
            }
        }
        let outcomes = self
            .batches
            .get(&batch.batch_id)
            .map(|entry| &entry.outcomes);
        let mut results = Vec::with_capacity(peers.len());
        for peer in peers {
            let (session_id, code) = match outcomes.and_then(|o| o.get(&peer)) {
                Some(Ok(session)) => (Some(session.to_hex_string()), None),
                Some(Err(error @ StartFailure::Known(_))) => (None, Some(error.code())),
                _ => {
                    return Err(CoreError::new(
                        ErrorCode::IoError,
                        "broadcast start not acknowledged",
                    ));
                }
            };
            results.push(BroadcastStartResult {
                peer_id: peer.to_hex_string(),
                started: session_id.is_some(),
                session_id,
                code,
            });
        }
        self.publish_event(CoreEvent::BroadcastStartReport {
            batch_id: batch.batch_id,
            results,
        })
        .await
    }
}

#[test]
fn full_ledger_rejects_new_batch_without_evicting_started_targets() -> Result<(), CoreError> {
    let mut batches = HashMap::new();
    let peer = Hex64::from_bytes([1; 32]);
    let session = SessionId::from_bytes([2; 16]);
    let sources = source_key(&[String::from("file.txt")]);
    let first_id = format!("{:032x}", 1);
    reserve_batch(&mut batches, &first_id, sources, &[peer])?
        .outcomes
        .insert(peer, Ok(session));
    for id in 2..=MAX_BATCHES {
        reserve_batch(&mut batches, &format!("{id:032x}"), sources, &[peer])?;
    }
    let new_id = format!("{:032x}", MAX_BATCHES + 1);
    assert!(reserve_batch(&mut batches, &new_id, sources, &[peer]).is_err());
    assert_eq!(batches.len(), MAX_BATCHES);
    let existing = reserve_batch(&mut batches, &first_id, sources, &[peer])?;
    assert!(matches!(existing.outcomes.get(&peer), Some(Ok(id)) if *id == session));
    Ok(())
}
