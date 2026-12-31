//! 会话控制状态。正文增量另行传输，控制变更发布完整快照。
#![allow(dead_code)]
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_SETTLED_REQUESTS: usize = 32;
const MAX_SETTLED_TASKS: usize = 64;
const MAX_SEEN_IDS: usize = 512;

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Delivery {
    Writing,
    AwaitingTurn,
    Accepted,
    Rejected,
    Unknown,
}

impl Delivery {
    pub fn is_settled(self) -> bool {
        matches!(self, Delivery::Accepted | Delivery::Rejected)
    }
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

impl TaskStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled
        )
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub turn_id: String,
    pub status: TaskStatus,
}

#[derive(Serialize, PartialEq, Eq, Debug, Clone, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub session_id: String,
    pub generation: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Owner {
    Turn(String),
    Task(String),
}

#[derive(Serialize, Default, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Control {
    foreground: Option<String>,
    requests: BTreeMap<String, Delivery>,
    tasks: BTreeMap<String, Task>,
    approvals: BTreeMap<String, Owner>,
    disconnected: bool,
}

impl Control {
    pub fn foreground(&self) -> Option<&str> {
        self.foreground.as_deref()
    }

    pub fn is_disconnected(&self) -> bool {
        self.disconnected
    }

    pub fn approval_count(&self) -> usize {
        self.approvals.len()
    }

    pub fn active_task_count(&self) -> usize {
        self.tasks
            .values()
            .filter(|t| matches!(t.status, TaskStatus::Running | TaskStatus::Unknown))
            .count()
    }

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

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    binding: Binding,
    revision: u32,
    control: Control,
    #[serde(skip)]
    seen_turns: BTreeSet<String>,
    #[serde(skip)]
    seen_turn_order: VecDeque<String>,
    #[serde(skip)]
    seen_tasks: BTreeSet<String>,
    #[serde(skip)]
    seen_task_order: VecDeque<String>,
    #[serde(skip)]
    seen_approvals: BTreeSet<String>,
    #[serde(skip)]
    seen_approval_order: VecDeque<String>,
    #[serde(skip)]
    settled_requests: VecDeque<String>,
    #[serde(skip)]
    settled_tasks: VecDeque<String>,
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
            seen_turn_order: VecDeque::new(),
            seen_tasks: BTreeSet::new(),
            seen_task_order: VecDeque::new(),
            seen_approvals: BTreeSet::new(),
            seen_approval_order: VecDeque::new(),
            settled_requests: VecDeque::new(),
            settled_tasks: VecDeque::new(),
        }
    }

    pub fn binding(&self) -> &Binding {
        &self.binding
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

    fn record_settled_request(&mut self, id: String) {
        self.settled_requests.push_back(id);
        while self.settled_requests.len() > MAX_SETTLED_REQUESTS {
            let Some(oldest) = self.settled_requests.pop_front() else {
                break;
            };
            if self
                .control
                .requests
                .get(&oldest)
                .is_some_and(|d| d.is_settled())
            {
                self.control.requests.remove(&oldest);
            }
        }
    }

    fn record_settled_task(&mut self, id: String) {
        self.settled_tasks.push_back(id);
        while self.settled_tasks.len() > MAX_SETTLED_TASKS {
            let Some(oldest) = self.settled_tasks.pop_front() else {
                break;
            };
            if self
                .control
                .tasks
                .get(&oldest)
                .is_some_and(|t| t.status.is_terminal())
            {
                self.control.tasks.remove(&oldest);
            }
        }
    }

    fn record_seen_turn(&mut self, id: String) {
        self.seen_turns.insert(id.clone());
        self.seen_turn_order.push_back(id);
        if self.seen_turn_order.len() > MAX_SEEN_IDS {
            let scan_limit = self.seen_turn_order.len();
            for _ in 0..scan_limit {
                if self.seen_turn_order.len() <= MAX_SEEN_IDS {
                    break;
                }
                let Some(oldest) = self.seen_turn_order.pop_front() else {
                    break;
                };
                let referenced = self.control.foreground.as_deref() == Some(oldest.as_str())
                    || self.control.tasks.values().any(|t| t.turn_id == oldest);
                if referenced {
                    self.seen_turn_order.push_back(oldest);
                } else {
                    self.seen_turns.remove(&oldest);
                }
            }
        }
    }

    fn record_seen_task(&mut self, id: String) {
        self.seen_tasks.insert(id.clone());
        self.seen_task_order.push_back(id);
        if self.seen_task_order.len() > MAX_SEEN_IDS {
            let scan_limit = self.seen_task_order.len();
            for _ in 0..scan_limit {
                if self.seen_task_order.len() <= MAX_SEEN_IDS {
                    break;
                }
                let Some(oldest) = self.seen_task_order.pop_front() else {
                    break;
                };
                if self.control.tasks.contains_key(&oldest) {
                    self.seen_task_order.push_back(oldest);
                } else {
                    self.seen_tasks.remove(&oldest);
                }
            }
        }
    }

    fn record_seen_approval(&mut self, id: String) {
        self.seen_approval_order.push_back(id);
        if self.seen_approval_order.len() > MAX_SEEN_IDS {
            let scan_limit = self.seen_approval_order.len();
            for _ in 0..scan_limit {
                if self.seen_approval_order.len() <= MAX_SEEN_IDS {
                    break;
                }
                let Some(oldest) = self.seen_approval_order.pop_front() else {
                    break;
                };
                if self.control.approvals.contains_key(&oldest) {
                    self.seen_approval_order.push_back(oldest);
                } else {
                    self.seen_approvals.remove(&oldest);
                }
            }
        }
    }

    pub fn apply(&mut self, binding: &Binding, change: Change<'_>) -> bool {
        use Change::*;
        if binding != &self.binding || self.control.disconnected {
            return false;
        }
        let Some(next) = self.revision.checked_add(1) else {
            return false;
        };
        let mut settled_request: Option<String> = None;
        let mut settled_task: Option<String> = None;
        let mut new_turn: Option<String> = None;
        let mut new_task: Option<String> = None;
        let mut new_approval: Option<String> = None;

        {
            let c = &mut self.control;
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
                    if state.is_settled() {
                        settled_request = Some(id.into());
                    }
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
                        settled_request = Some(key.into());
                    }
                    new_turn = Some(id.into());
                    c.foreground = Some(id.into());
                }
                Finish(id) if c.foreground.as_deref() == Some(id) => {
                    c.foreground = None;
                    c.approvals
                        .retain(|_, owner| !matches!(owner, Owner::Turn(t) if t == id));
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
                        if self.seen_tasks.contains(id) {
                            return false;
                        }
                        new_task = Some(id.into());
                        c.tasks.insert(
                            id.into(),
                            self::Task {
                                turn_id: turn.into(),
                                status,
                            },
                        );
                    }
                    if status.is_terminal() {
                        c.approvals
                            .retain(|_, owner| !matches!(owner, Owner::Task(t) if t == id));
                        settled_task = Some(id.into());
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
                    new_approval = Some(id.into());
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
        }

        if let Some(id) = new_turn {
            self.record_seen_turn(id);
        }
        if let Some(id) = new_task {
            self.record_seen_task(id);
        }
        if let Some(id) = new_approval {
            self.record_seen_approval(id);
        }
        if let Some(id) = settled_request {
            self.record_settled_request(id);
        }
        if let Some(id) = settled_task {
            self.record_settled_task(id);
        }

        self.revision = next;
        true
    }
}
