//! One FIFO per named world. The stream owns task reservations through commit completion.
use super::{ChunkSlot, ComputeResult, StreamState, World, WorldState};
use crate::world::database::CommitHandle;
use std::sync::{
    Mutex,
    mpsc::{self, Receiver, Sender},
};
use std::thread::{self, JoinHandle};

enum WriteRequest {
    Chunks(Vec<ComputeResult>),
    Timers,
    Progress(WorldState, Option<Sender<Result<(), String>>>),
}

// A batch keeps its original task and byte reservations through the commit receipt.
// This bounds the queue even when the disk falls behind or the camera teleports.
pub(super) struct CommitWorker {
    tx: Option<Sender<WriteRequest>>,
    errors: Mutex<Receiver<String>>,
    join: Option<JoinHandle<()>>,
}

impl Drop for CommitWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(join) = self.join.take()
            && join.join().is_err()
        {
            log::error!("世界写入线程异常退出");
        }
    }
}

impl StreamState {
    pub(in crate::world) fn start_writer(&mut self, writer: CommitHandle) -> std::io::Result<()> {
        let (tx, rx) = mpsc::channel::<WriteRequest>();
        let (error_tx, errors) = mpsc::channel();
        let receipts = self.compute_tx.clone();
        let join = thread::Builder::new()
            .name("mc-world-writer".into())
            .spawn(move || {
                for request in rx {
                    let batch = match request {
                        WriteRequest::Chunks(batch) => batch,
                        WriteRequest::Timers => {
                            if let Err(error) = writer.save_timers() {
                                let _ = error_tx.send(error.to_string());
                            }
                            continue;
                        }
                        WriteRequest::Progress(state, ack) => {
                            let result = writer.save_progress(state).map_err(|e| e.to_string());
                            log::info!(target: "runtime", "save elapsed_s={:.2} explicit={} result={result:?}",
                                state.elapsed_seconds, ack.is_some());
                            if let Some(ack) = ack {
                                let _ = ack.send(result);
                            } else if let Err(error) = result {
                                log::error!("自动保存进度失败: {error}");
                                let _ = error_tx.send(error);
                            }
                            continue;
                        }
                    };
                    let chunks: Vec<_> = batch
                        .iter()
                        .map(|r| {
                            let Ok(ChunkSlot::Full(chunk)) = &r.slot else {
                                unreachable!()
                            };
                            (r.token.pos, chunk.as_ref())
                        })
                        .collect();
                    let saved = writer.publish(&chunks).map_err(|e| e.to_string());
                    if let Err(e) = &saved {
                        log::error!("世界区块提交失败: {e}");
                    }
                    for mut result in batch {
                        result.generated = false;
                        if let Err(error) = &saved {
                            result.slot = Err(error.clone());
                        }
                        // Closing the world drops the receiver. Finish all accepted writes anyway.
                        let _ = receipts.send(result);
                    }
                }
            })?;
        self.writer = Some(CommitWorker {
            tx: Some(tx),
            errors: Mutex::new(errors),
            join: Some(join),
        });
        Ok(())
    }
}

impl World {
    fn queue_progress(
        &self,
        state: WorldState,
        ack: Option<Sender<Result<(), String>>>,
    ) -> Result<(), String> {
        self.stream
            .writer
            .as_ref()
            .and_then(|writer| writer.tx.as_ref())
            .ok_or("临时世界不存档")?
            .send(WriteRequest::Progress(state, ack))
            .map_err(|_| "世界写入线程已关闭".into())
    }

    pub(crate) fn autosave_progress(&self, state: WorldState) -> Result<(), String> {
        self.queue_progress(state, None)
    }

    // Explicit saves also act as a barrier for earlier writes from this session.
    pub(crate) fn save_progress(&self, state: WorldState) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.queue_progress(state, Some(tx))?;
        rx.recv().map_err(|_| "世界写入线程未返回保存结果")?
    }
}

impl CommitWorker {
    pub(super) fn save_timers(&self) -> Result<(), String> {
        self.tx
            .as_ref()
            .unwrap()
            .send(WriteRequest::Timers)
            .map_err(|_| "世界写入线程已关闭".into())
    }

    pub(super) fn poll_error(&self) -> Result<Option<String>, String> {
        match self.errors.lock().unwrap().try_recv() {
            Ok(error) => Ok(Some(format!("自动保存进度失败: {error}"))),
            Err(mpsc::TryRecvError::Disconnected) => Err("世界写入线程已关闭".into()),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
        }
    }

    pub(super) fn submit(&self, batch: Vec<ComputeResult>) -> Result<(), Vec<ComputeResult>> {
        self.tx
            .as_ref()
            .unwrap()
            .send(WriteRequest::Chunks(batch))
            .map_err(|err| {
                let WriteRequest::Chunks(batch) = err.0 else {
                    unreachable!()
                };
                batch
            })
    }
}
