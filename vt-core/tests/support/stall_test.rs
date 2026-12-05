use super::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A runtime of two workers whose park hooks `activity` installed, watched with a dump that writes nothing.
fn watched(
    events: &crate::events::test_support::TestEvents,
) -> (tokio::runtime::Runtime, Activity) {
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    builder.worker_threads(2).enable_time();
    let activity = Activity::observe(&mut builder, 2);
    let runtime = builder.build().unwrap();
    watch(
        &events.handle(),
        runtime.handle(),
        &activity,
        |_: &std::path::Path| Ok(()),
    )
    .unwrap();
    (runtime, activity)
}

/// A runtime whose workers all wait for an event cannot be stalled, so the watch does not wake while it waits.
#[test]
fn the_watch_of_a_waiting_runtime_does_not_wake() {
    let events = crate::events::test_support::TestEvents::new();
    let (runtime, activity) = watched(&events);
    runtime.block_on(async { tokio::task::spawn(async {}).await.unwrap() });
    // The watch reads the heartbeat of the last work once and then waits with the runtime.
    std::thread::sleep(BEAT * 3);
    let before = activity.watch_wakes();
    std::thread::sleep(BEAT * 8);
    assert_eq!(
        activity.watch_wakes() - before,
        0,
        "the watch woke while every worker of the runtime waited"
    );
}

/// A worker that is blocked after the runtime waited is a stall: the work that ends the wait wakes the watch.
#[test]
fn a_runtime_blocked_after_a_wait_is_recorded() {
    let events = crate::events::test_support::TestEvents::new();
    let (runtime, _activity) = watched(&events);
    std::thread::sleep(BEAT * 4);
    // Both workers are held by a blocking call, so no task of the runtime runs.
    runtime.block_on(async {
        let blocked = (0..2)
            .map(|_| tokio::spawn(async { std::thread::sleep(Duration::from_millis(1600)) }))
            .collect::<Vec<_>>();
        for task in blocked {
            task.await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(800)).await;
    });
    let lines = events.lines();
    let named = |name: &str| lines.iter().filter(|line| line["event"] == name).count();
    assert_eq!(
        named("sidecar.vt.runtime_stall"),
        1,
        "one stall of the blocked runtime: {lines:?}"
    );
    assert_eq!(
        named("sidecar.vt.runtime_resumed"),
        1,
        "the end of the stall is recorded"
    );
}

#[test]
fn a_blocked_runtime_is_recorded_with_the_stacks_of_its_threads_and_its_end() {
    let events = crate::events::test_support::TestEvents::new();
    let mut builder = tokio::runtime::Builder::new_current_thread();
    builder.enable_time();
    let activity = Activity::observe(&mut builder, 1);
    let runtime = builder.build().unwrap();
    let dumps = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&dumps);
    watch(
        &events.handle(),
        runtime.handle(),
        &activity,
        move |path: &std::path::Path| {
            recorded.lock().unwrap().push(path.to_path_buf());
            Ok(())
        },
    )
    .unwrap();
    runtime.block_on(async {
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        // The only thread of the runtime is held by a blocking call, so no task of the runtime runs.
        std::thread::sleep(std::time::Duration::from_millis(1600));
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    });
    let lines = events.lines();
    let named = |name: &str| {
        lines
            .iter()
            .filter(|line| line["event"] == name)
            .collect::<Vec<_>>()
    };
    let stalls = named("sidecar.vt.runtime_stall");
    assert_eq!(
        stalls.len(),
        1,
        "one stall of the blocked runtime: {lines:?}"
    );
    assert!(stalls[0]["fields"]["late_ms"].as_u64().unwrap() >= 1000);
    let dump = named("sidecar.vt.stall_dump");
    assert_eq!(dump.len(), 1);
    let path = dump[0]["fields"]["path"].as_str().unwrap();
    assert!(
        path.contains("stall-vt-"),
        "the dump file is named after the service: {path}"
    );
    assert_eq!(dumps.lock().unwrap().len(), 1);
    let resumed = named("sidecar.vt.runtime_resumed");
    assert_eq!(resumed.len(), 1, "the end of the stall is recorded");
    assert!(resumed[0]["fields"]["stalled_ms"].as_u64().unwrap() >= 1000);
}
