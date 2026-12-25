//! The public agent API delivers rich metadata while the model gets a receipt.
mod common;

use common::{ask, calls, is_turn_over, session, tool_result_of, until, TempProject};
use serde_json::json;
use std::sync::Arc;
use yaca_core::event::AgentEvent;
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::{Mode, Workspace};

#[tokio::test]
async fn send_delivers_a_file_without_returning_its_contents_to_the_model() {
    let dir = TempProject::new();
    dir.write("result.csv", "name,value\nprivate-content,42\n");
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "s1",
            "Send",
            json!({ "path": "result.csv", "title": "Result", "caption": "Ready" }),
        )])),
        Turn::Events(script_text("done")),
    ]));
    let handle = session(&dir, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();
    ask(&handle, "deliver the file").await;
    let seen = until(&mut rx, is_turn_over).await;
    let files: Vec<_> = seen
        .iter()
        .filter_map(|e| match e {
            AgentEvent::FileSent { file } => Some(file),
            _ => None,
        })
        .collect();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].title, "Result");
    assert_eq!(files[0].mime, "text/csv");
    let reader = Workspace::open(handle.state().delivery_root.unwrap()).unwrap();
    assert_eq!(
        yaca_core::sent::preview(&reader, files[0].id.as_str()).unwrap(),
        "name,value\nprivate-content,42\n"
    );
    let (result, is_error) = tool_result_of(&provider, "s1");
    assert!(!is_error, "{result}");
    assert!(result.contains("Success:"), "{result}");
    assert!(!result.contains("private-content"), "{result}");
    let started = seen
        .iter()
        .position(|e| matches!(e, AgentEvent::ToolCallStarted { tool, .. } if tool == "Send"))
        .unwrap();
    let delivered = seen
        .iter()
        .position(|e| matches!(e, AgentEvent::FileSent { .. }))
        .unwrap();
    let finished = seen
        .iter()
        .position(|e| matches!(e, AgentEvent::ToolCallFinished { .. }))
        .unwrap();
    assert!(started < delivered && delivered < finished);
}

#[tokio::test]
async fn send_supports_grouped_files_and_validates_all_paths_before_emitting() {
    let dir = TempProject::new();
    dir.write("reports/a.txt", "alpha");
    dir.write("reports/b.csv", "k,v\n1,2\n");
    std::fs::create_dir_all(dir.path().join("empty_dir")).unwrap();

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[
            (
                "batch-ok",
                "Send",
                json!({
                    "files": [
                        { "path": "reports/a.txt", "title": "Alpha", "description": "Notes" },
                        { "path": "reports/b.csv", "title": "Metrics" }
                    ]
                }),
            ),
            (
                "batch-bad",
                "Send",
                json!({
                    "files": [
                        { "path": "reports/a.txt" },
                        { "path": "reports/missing.txt" }
                    ]
                }),
            ),
            (
                "dir-bad",
                "Send",
                json!({ "files": [{ "path": "empty_dir" }] }),
            ),
        ])),
        Turn::Events(script_text("done")),
    ]));

    let handle = session(&dir, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();
    ask(&handle, "deliver batch").await;
    let seen = until(&mut rx, is_turn_over).await;

    let files: Vec<_> = seen
        .iter()
        .filter_map(|e| match e {
            AgentEvent::FileSent { file } => Some(file),
            _ => None,
        })
        .collect();
    // Only the first valid batch emits events; invalid calls emit nothing.
    assert_eq!(files.len(), 2);
    assert!(files[0].batch_id.is_some());
    assert_eq!(files[0].batch_id, files[1].batch_id);
    assert_eq!(files[0].display_path.as_deref(), Some("reports/a.txt"));
    assert_eq!(files[0].caption.as_deref(), Some("Notes"));
    assert_eq!(files[1].display_path.as_deref(), Some("reports/b.csv"));

    let (ok_res, ok_err) = tool_result_of(&provider, "batch-ok");
    assert!(!ok_err, "{ok_res}");
    assert!(ok_res.contains("2 files"), "{ok_res}");
    assert!(!ok_res.contains("alpha"), "{ok_res}");

    let (bad_res, bad_err) = tool_result_of(&provider, "batch-bad");
    assert!(bad_err, "{bad_res}");
    assert!(bad_res.contains("not found"), "{bad_res}");

    let (dir_res, dir_err) = tool_result_of(&provider, "dir-bad");
    assert!(dir_err, "{dir_res}");
    assert!(dir_res.contains("directory"), "{dir_res}");
}
