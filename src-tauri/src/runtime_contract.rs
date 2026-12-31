//! 会话控制状态。正文增量另行传输，控制变更发布完整快照。
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Delivery {
    Writing,
    AwaitingTurn,
    Accepted,
    Rejected,
    Unknown,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
    Unknown,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    turn_id: String,
    status: TaskStatus,
}

#[derive(Serialize, PartialEq, Eq, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub session_id: String,
    pub generation: String,
}

#[derive(Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Owner {
    Turn(String),
    Task(String),
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Control {
    foreground: Option<String>,
    requests: BTreeMap<String, Delivery>,
    tasks: BTreeMap<String, Task>,
    approvals: BTreeMap<String, Owner>,
    disconnected: bool,
}

impl Control {
    pub fn can_send(&self) -> bool {
        !self.disconnected && self.foreground.is_none() && !self.pending()
    }

    fn pending(&self) -> bool {
        self.requests.values().any(|v| {
            matches!(
                v,
                Delivery::Writing | Delivery::AwaitingTurn | Delivery::Unknown
            )
        })
    }

    pub fn has_work(&self) -> bool {
        self.foreground.is_some()
            || !self.approvals.is_empty()
            || self.pending()
            || self
                .tasks
                .values()
                .any(|t| matches!(t.status, TaskStatus::Running | TaskStatus::Unknown))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    binding: Binding,
    revision: u32,
    control: Control,
    #[serde(skip)]
    seen_turns: BTreeSet<String>,
    #[serde(skip)]
    seen_approvals: BTreeSet<String>,
}

/// 所有 ID 由适配器归一为绑定内唯一 ID。自动轮次没有发送请求。
pub enum Change<'a> {
    Submit(&'a str),
    Receipt(&'a str, Delivery),
    Start(&'a str, Option<&'a str>),
    Finish(&'a str),
    Task(&'a str, &'a str, TaskStatus),
    Ask(&'a str, Owner),
    Resolve(&'a str),
    Disconnect,
}

impl Session {
    pub fn new(binding: Binding) -> Self {
        Self {
            binding,
            revision: 0,
            control: Control::default(),
            seen_turns: BTreeSet::new(),
            seen_approvals: BTreeSet::new(),
        }
    }
    pub fn control(&self) -> &Control {
        &self.control
    }
    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// 实例管理器还须在同一临界区复核全部绑定、在途 RPC 和通知队列。
    pub fn idle_at(&self, observed: u32) -> bool {
        observed == self.revision && !self.control.disconnected && !self.control.has_work()
    }

    pub fn apply(&mut self, binding: &Binding, change: Change<'_>) -> bool {
        use Change::*;
        let c = &mut self.control;
        if binding != &self.binding || c.disconnected {
            return false;
        }
        let Some(next) = self.revision.checked_add(1) else {
            return false;
        };
        match change {
            Submit(id) if c.can_send() && !c.requests.contains_key(id) => {
                c.requests.insert(id.into(), Delivery::Writing);
            }
            Receipt(id, state) => {
                let Some(old) = c.requests.get_mut(id) else {
                    return false;
                };
                if !matches!(
                    (*old, state),
                    (
                        Delivery::Writing,
                        Delivery::AwaitingTurn | Delivery::Rejected | Delivery::Unknown
                    ) | (
                        Delivery::Unknown,
                        Delivery::AwaitingTurn | Delivery::Rejected
                    )
                ) {
                    return false;
                }
                *old = state;
            }
            Start(id, request) if c.foreground.is_none() && !self.seen_turns.contains(id) => {
                if let Some(key) = request {
                    let Some(old) = c.requests.get_mut(key) else {
                        return false;
                    };
                    if matches!(*old, Delivery::Accepted | Delivery::Rejected) {
                        return false;
                    }
                    *old = Delivery::Accepted;
                }
                self.seen_turns.insert(id.into());
                c.foreground = Some(id.into());
            }
            Finish(id) if c.foreground.as_deref() == Some(id) => {
                c.foreground = None;
                c.approvals
                    .retain(|_, owner| !matches!(owner,Owner::Turn(t) if t==id));
            }
            Task(id, turn, status) => {
                if !self.seen_turns.contains(turn) {
                    return false;
                }
                if let Some(old) = c.tasks.get_mut(id) {
                    if old.turn_id != turn
                        || !matches!(old.status, TaskStatus::Running | TaskStatus::Unknown)
                        || status == old.status
                    {
                        return false;
                    }
                    old.status = status;
                } else {
                    c.tasks.insert(
                        id.into(),
                        self::Task {
                            turn_id: turn.into(),
                            status,
                        },
                    );
                }
                if matches!(
                    status,
                    TaskStatus::Completed | TaskStatus::Cancelled | TaskStatus::Failed
                ) {
                    c.approvals
                        .retain(|_, owner| !matches!(owner,Owner::Task(t) if t==id));
                }
            }
            Ask(id, owner) => {
                let live = match &owner {
                    Owner::Turn(t) => c.foreground.as_ref() == Some(t),
                    Owner::Task(t) => c
                        .tasks
                        .get(t)
                        .is_some_and(|v| v.status == TaskStatus::Running),
                };
                if !live || !self.seen_approvals.insert(id.into()) {
                    return false;
                }
                c.approvals.insert(id.into(), owner);
            }
            Resolve(id) => {
                if c.approvals.remove(id).is_none() {
                    return false;
                }
            }
            Disconnect => {
                c.disconnected = true;
                c.foreground = None;
                c.approvals.clear();
                for state in c.requests.values_mut() {
                    if *state == Delivery::Writing {
                        *state = Delivery::Unknown;
                    }
                }
                for task in c.tasks.values_mut() {
                    if task.status == TaskStatus::Running {
                        task.status = TaskStatus::Unknown;
                    }
                }
            }
            _ => return false,
        }
        self.revision = next;
        true
    }
}
