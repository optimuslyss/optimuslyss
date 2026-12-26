//! The policy gate and the subscription slots (SRS §8.3, §8.5; m3-plano §8).
//!
//! Before any agent starts: provider ready and its binary passed, terms of the
//! use case, principal, then a slot of the subscription. Steps 5 (budget, M6)
//! and 7 (team limits) live with their features.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use oly_catalog::TermsState;
use oly_domain::events::{EventData, SlotUsage, TaskStatus, TaskUpdate};
use oly_domain::{ApiError, Billing, ProviderKind, ProviderStatus, Vendor};
use oly_store::repo::{providers::Provider, tasks};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::connector::vendor_name;
use crate::{Core, now_iso};

/// The owner, who alone may start a subscription (§8.3, rule 3).
pub(crate) const OWNER: &str = "owner";
/// The only use case of the desktop in M3 (server and channels: M7).
pub(crate) const DESKTOP: &str = "desktop_interactive";

#[derive(Default)]
pub(crate) struct Slot {
    running: u32,
    /// Waiting tasks, first come first served.
    queue: VecDeque<(u64, oneshot::Sender<()>)>,
    next: u64,
}

/// A slot of a subscription; frees it (or hands it to the next) when dropped.
pub(crate) struct SlotGuard {
    core: Arc<Core>,
    vendor: Vendor,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        let mut slots = self.core.slots.lock().unwrap_or_else(|e| e.into_inner());
        let slot = slots.entry(self.vendor).or_default();
        // Hand the slot over; a waiter that left already is skipped.
        let handed = loop {
            match slot.queue.pop_front() {
                Some((_, tx)) => {
                    if tx.send(()).is_ok() {
                        break true;
                    }
                }
                None => break false,
            }
        };
        if !handed {
            slot.running = slot.running.saturating_sub(1);
        }
        let (running, queued) = (slot.running, slot.queue.len());
        drop(slots);
        let core = self.core.clone();
        let vendor = self.vendor;
        tokio::spawn(async move { core.publish_slots(vendor, running, queued).await });
    }
}

impl Core {
    /// Steps 1 to 4 of §8.5, which never wait. `case` is the use case of the
    /// terms (`desktop_interactive` in M3); `principal` comes from the root task.
    pub(crate) fn gate(&self, p: &Provider, principal: &str, case: &str) -> Result<(), ApiError> {
        // 1. Ready, and for a CLI: logged in, binary passed (status set by cli_verify).
        if p.kind == ProviderKind::Cli && p.status != ProviderStatus::Connected {
            let code = p.status_detail.as_deref().unwrap_or("cli_logged_out");
            return Err(ApiError::new(code));
        }
        let auth = match p.billing {
            Billing::Subscription => "subscription",
            Billing::Metered => "api_key",
            Billing::Local => return Ok(()),
        };
        // 2-3. Terms of the use case; a subscription without reviewed terms never runs.
        match self.catalog.terms(&vendor_name(p.vendor), auth, case) {
            Some(TermsState::Blocked) => {
                return Err(ApiError::new("terms_blocked").with_param("case", case));
            }
            None if p.billing == Billing::Subscription => {
                return Err(ApiError::new("terms_blocked").with_param("case", case));
            }
            _ => {}
        }
        // 4. Only the owner starts a subscription.
        if p.billing == Billing::Subscription && principal != OWNER {
            return Err(ApiError::new("subscription_owner_only"));
        }
        Ok(())
    }

    /// Step 6: a slot of `p`'s subscription. Waits its turn (FIFO), with the
    /// task in `waiting_slot`, until a slot frees or `cancel` fires (`None`).
    /// Providers that are not subscriptions get a slot at once.
    pub(crate) async fn acquire_slot(
        self: &Arc<Self>,
        p: &Provider,
        task: (&str, &str),
        cancel: &CancellationToken,
    ) -> Option<Option<SlotGuard>> {
        if p.billing != Billing::Subscription {
            return Some(None);
        }
        let limit = self
            .settings_get()
            .await
            .map(|s| s.cli_slots)
            .unwrap_or(crate::app::CLI_SLOTS_DEFAULT);
        let vendor = p.vendor;
        // Decided under the lock, awaited after it (no guard across an await).
        let waiting = {
            let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            let slot = slots.entry(vendor).or_default();
            if slot.running < limit && slot.queue.is_empty() {
                slot.running += 1;
                Err((slot.running, slot.queue.len()))
            } else {
                let (tx, rx) = oneshot::channel();
                slot.next += 1;
                let ticket = slot.next;
                slot.queue.push_back((ticket, tx));
                Ok((ticket, rx, slot.running, slot.queue.len()))
            }
        };
        let (ticket, rx, running, queued) = match waiting {
            Err((running, queued)) => {
                self.publish_slots(vendor, running, queued).await;
                return Some(Some(SlotGuard {
                    core: self.clone(),
                    vendor,
                }));
            }
            Ok(w) => w,
        };
        self.publish_slots(vendor, running, queued).await;
        self.set_task(task, TaskStatus::WaitingSlot).await;
        tokio::select! {
            biased;
            got = rx => {
                if got.is_err() {
                    return None;
                }
                self.set_task(task, TaskStatus::Running).await;
                Some(Some(SlotGuard { core: self.clone(), vendor }))
            }
            _ = cancel.cancelled() => {
                let (running, queued) = {
                    let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
                    let slot = slots.entry(vendor).or_default();
                    slot.queue.retain(|(t, _)| *t != ticket);
                    (slot.running, slot.queue.len())
                };
                self.publish_slots(vendor, running, queued).await;
                None
            }
        }
    }

    async fn publish_slots(&self, vendor: Vendor, running: u32, queued: usize) {
        let limit = self
            .settings_get()
            .await
            .map(|s| s.cli_slots)
            .unwrap_or(crate::app::CLI_SLOTS_DEFAULT);
        self.hub.publish(
            "slot.usage",
            now_iso(),
            EventData::SlotUsage(SlotUsage {
                vendor,
                running,
                limit,
                queued: u32::try_from(queued).unwrap_or(u32::MAX),
            }),
        );
    }

    /// Saves and announces a task's state while it waits.
    async fn set_task(&self, (task_id, thread_id): (&str, &str), status: TaskStatus) {
        let id = task_id.to_owned();
        let _ = self
            .store
            .write(move |tx| tasks::set_status(tx, &id, status, None, None))
            .await;
        self.hub.publish(
            "task.updated",
            now_iso(),
            EventData::TaskUpdated(TaskUpdate {
                task_id: task_id.to_owned(),
                thread_id: thread_id.to_owned(),
                status,
                message_id: None,
                error: None,
            }),
        );
    }
}

/// Slots by subscription vendor.
pub(crate) type Slots = std::sync::Mutex<HashMap<Vendor, Slot>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::TestCore;
    use oly_store::repo::providers::{self, NewProvider};

    async fn subscription(t: &TestCore) -> Provider {
        let row = NewProvider {
            id: "prv_cc".into(),
            kind: ProviderKind::Cli,
            vendor: Vendor::ClaudeCode,
            billing: Billing::Subscription,
            label: "Claude Code".into(),
            base_url: None,
            secret_id: None,
            status: ProviderStatus::Connected,
            status_detail: None,
            config: serde_json::json!({}),
        };
        t.core
            .store
            .write(move |tx| providers::insert(tx, &row))
            .await
            .unwrap();
        t.core.provider("prv_cc").await.unwrap()
    }

    #[tokio::test]
    async fn the_third_agent_on_a_subscription_waits_its_turn() {
        let t = TestCore::start().await;
        let p = subscription(&t).await;
        let token = CancellationToken::new();
        let a = t.core.acquire_slot(&p, ("t1", "h1"), &token).await.unwrap();
        let b = t.core.acquire_slot(&p, ("t2", "h2"), &token).await.unwrap();
        assert!(a.is_some() && b.is_some());
        let core = t.core.clone();
        let p3 = p.clone();
        let third = tokio::spawn(async move {
            let tok = CancellationToken::new();
            core.acquire_slot(&p3, ("t3", "h3"), &tok).await
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(
            !third.is_finished(),
            "a third slot was given past the limit of 2"
        );
        drop(a);
        let c = third.await.unwrap().flatten();
        assert!(c.is_some(), "the freed slot went to the waiting task");
        // Waiting can be cancelled: the waiter leaves the queue.
        let cancel = CancellationToken::new();
        let core = t.core.clone();
        let (p4, c4) = (p.clone(), cancel.clone());
        let fourth =
            tokio::spawn(async move { core.acquire_slot(&p4, ("t4", "h4"), &c4).await.is_none() });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        cancel.cancel();
        assert!(fourth.await.unwrap());
        assert!(
            t.core.slots.lock().unwrap()[&Vendor::ClaudeCode]
                .queue
                .is_empty()
        );
        drop((b, c));
    }

    #[tokio::test]
    async fn only_the_owner_starts_a_subscription_and_blocked_terms_never_run() {
        let t = TestCore::start().await;
        let p = subscription(&t).await;
        assert!(t.core.gate(&p, OWNER, DESKTOP).is_ok());
        assert_eq!(
            t.core.gate(&p, "guest:telegram", DESKTOP).unwrap_err().code,
            "subscription_owner_only"
        );
        assert_eq!(
            t.core.gate(&p, OWNER, "webhook").unwrap_err().code,
            "terms_blocked"
        );
        let mut logged_out = p.clone();
        logged_out.status = ProviderStatus::Error;
        logged_out.status_detail = Some("cli_logged_out".into());
        assert_eq!(
            t.core.gate(&logged_out, OWNER, DESKTOP).unwrap_err().code,
            "cli_logged_out"
        );
    }
}
