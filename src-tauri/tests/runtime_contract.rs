#[path = "../src/runtime_contract.rs"]
mod contract;
use contract::Owner;
use contract::{Binding, Change::*, Delivery, Session, TaskStatus::*};
use serde_json::{json, Value};

fn binding() -> Binding {
    Binding {
        session_id: "chat".into(),
        generation: "instance-1".into(),
    }
}

#[test]
fn background_outlives_turn_and_approval_survives_followup() {
    let key = binding();
    let mut s = Session::new(key.clone());
    for e in [
        Submit("q"),
        Receipt("q", Delivery::AwaitingTurn),
        Start("first", Some("q")),
        Task("a", "first", Running),
        Task("b", "first", Running),
        Task("c", "first", Running),
        Finish("first"),
        Ask("permission", Owner::Task("a".into())),
    ] {
        assert!(s.apply(&key, e));
    }
    let expected: Value =
        serde_json::from_str(include_str!("../../tests/runtime-control.json")).unwrap();
    assert_eq!(json!(s), expected);
    assert!(s.control().can_send() && s.control().has_work());
    assert!(!s.idle_at(s.revision()));
    for stale in [
        Binding {
            generation: "old".into(),
            ..key.clone()
        },
        Binding {
            session_id: "else".into(),
            ..key.clone()
        },
    ] {
        assert!(!s.apply(&stale, Resolve("permission")));
    }
    assert!(s.apply(&key, Start("auto", None)));
    assert!(!s.apply(&key, Finish("first")));
    assert!(!s.apply(&key, Submit("follow")));
    assert!(s.apply(&key, Resolve("permission")));
    assert!(!s.apply(&key, Ask("permission", Owner::Task("a".into()))));
    assert!(s.apply(&key, Finish("auto")));
    assert!(!s.apply(&key, Start("auto", None)));
    assert!(s.apply(&key, Submit("follow")));
    assert!(s.apply(&key, Start("second", Some("follow"))));
    assert!(!s.apply(&key, Task("a", "second", Completed)));
    for (id, state) in [("a", Completed), ("b", Failed), ("c", Cancelled)] {
        assert!(s.apply(&key, Task(id, "first", state)));
        assert!(!s.apply(&key, Task(id, "first", Running)));
    }
    assert_eq!(json!(s)["control"]["foreground"], "second");
    assert!(s.apply(&key, Finish("second")));
    assert!(s.idle_at(s.revision()));
}

#[test]
fn idle_timer_and_delivery_are_fenced() {
    let k = binding();
    let mut s = Session::new(k.clone());
    let timer = s.revision();
    assert!(s.apply(&k, Submit("q")));
    assert!(s.apply(&k, Receipt("q", Delivery::Unknown)));
    assert!(!s.apply(&k, Submit("retry")));
    assert!(s.apply(&k, Receipt("q", Delivery::Rejected)));
    assert!(!s.idle_at(timer));
    assert!(s.idle_at(s.revision()));
    assert!(s.apply(&k, Submit("retry")));
    assert!(s.apply(&k, Receipt("retry", Delivery::AwaitingTurn)));
    assert!(!s.control().can_send());
    assert!(!s.idle_at(s.revision()));
}

#[test]
fn disconnect_invalidates_approvals_without_claiming_success() {
    let k = binding();
    let mut s = Session::new(k.clone());
    for e in [
        Start("a", None),
        Task("job", "a", Running),
        Finish("a"),
        Ask("id", Owner::Task("job".into())),
        Submit("q"),
        Disconnect,
    ] {
        assert!(s.apply(&k, e));
    }
    let v = &json!(s)["control"];
    assert_eq!(v["requests"]["q"], "unknown");
    assert_eq!(v["tasks"]["job"]["status"], "unknown");
    assert_eq!(v["approvals"], json!({}));
    assert!(!s.apply(&k, Resolve("id")));
    assert!(!s.control().can_send());
}

#[test]
fn validate_approval_owner_and_reconcile_unknown_job() {
    let k = binding();
    let mut s = Session::new(k.clone());
    let ask = || Ask("p", Owner::Task("same".into()));
    assert!(!s.apply(&k, ask()));
    assert!(!s.apply(&k, Task("same", "missing", Running)));
    for change in [
        Start("same", None),
        Task("same", "same", Running),
        ask(),
        Ask("other", Owner::Turn("same".into())),
        Finish("same"),
    ] {
        assert!(s.apply(&k, change));
    }
    assert_eq!(
        json!(s)["control"]["approvals"],
        json!({"p":{"task":"same"}})
    );
    assert!(!s.apply(&k, Ask("late", Owner::Turn("same".into()))));
    assert!(s.apply(&k, Task("same", "same", Unknown)));
    assert!(!s.idle_at(s.revision()));
    assert!(s.apply(&k, Task("same", "same", Running)));
    assert!(s.apply(&k, Resolve("p")));
    assert!(s.apply(&k, Ask("again", Owner::Task("same".into()))));
    assert!(s.apply(&k, Task("same", "same", Unknown)));
    assert!(s.apply(&k, Task("same", "same", Completed)));
    assert!(!s.apply(&k, Ask("late", Owner::Task("same".into()))));
    assert!(s.idle_at(s.revision()));
}
