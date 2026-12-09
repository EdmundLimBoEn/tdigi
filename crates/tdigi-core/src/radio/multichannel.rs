//! Independent receiver sessions feeding one tagged event stream.
use crate::{
    Cancel, Result, Session, SessionStats, radio::interfaces::ReceiverId, session::SessionEvent,
};
use std::{collections::HashSet, sync::mpsc, thread};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChannelIdentity {
    pub radio_id: String,
    pub receiver_id: ReceiverId,
    pub channel_id: String,
}

pub struct DecodeChannel {
    pub identity: ChannelIdentity,
    pub session: Session,
}

pub enum ChannelEvent {
    Event {
        identity: ChannelIdentity,
        event: SessionEvent,
    },
    Finished {
        identity: ChannelIdentity,
        result: std::result::Result<SessionStats, String>,
    },
}

/// Each channel owns its capture and decoder session. A source or decoder
/// failure ends only that channel. Events are delivered in arrival order;
/// their decode records retain their own UTC, mode, slice and dial frequency.
pub fn run_channels(
    channels: Vec<DecodeChannel>,
    cancel: &Cancel,
    mut consume: impl FnMut(ChannelEvent),
) -> Result<()> {
    let mut ids = HashSet::new();
    for channel in &channels {
        let id = &channel.identity;
        if id.radio_id.is_empty()
            || id.receiver_id.0.is_empty()
            || id.channel_id.is_empty()
            || !ids.insert(id.clone())
        {
            return Err("empty or duplicate decode channel identity".into());
        }
    }
    thread::scope(|scope| {
        let (sender, receiver) = mpsc::sync_channel(64);
        let mut workers = Vec::with_capacity(channels.len());
        for channel in channels {
            let identity = channel.identity;
            let thread_identity = identity.clone();
            let tx = sender.clone();
            let channel_cancel = cancel.child();
            let worker = scope.spawn(move || {
                let result = channel
                    .session
                    .run_events(
                        &channel_cancel,
                        |event| {
                            if tx
                                .send(ChannelEvent::Event {
                                    identity: thread_identity.clone(),
                                    event,
                                })
                                .is_err()
                            {
                                channel_cancel.cancel();
                            }
                        },
                        None,
                    )
                    .map_err(|error| error.to_string());
                let _ = tx.send(ChannelEvent::Finished {
                    identity: thread_identity,
                    result,
                });
            });
            workers.push((identity, worker));
        }
        drop(sender);
        for event in receiver {
            consume(event);
        }
        for (identity, worker) in workers {
            if worker.join().is_err() {
                consume(ChannelEvent::Finished {
                    identity,
                    result: Err("decode channel panicked".into()),
                });
            }
        }
    });
    Ok(())
}
