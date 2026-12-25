//! A file attached with a message counts as read from the moment the message
//! is taken in (§7.2). The human attached it, so the agent must not be made to
//! read it again before editing it: that is what the read-before-edit rule
//! would otherwise do.

mod common;

use std::sync::Arc;

use serde_json::json;
use yaca_core::event::AgentEvent;
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::{Command, Mode};

use common::{calls, is_turn_over, session, until, TempProject};

#[tokio::test]
async fn an_attached_file_can_be_edited_without_reading_it_first() {
    let dir = TempProject::new();
    dir.write("notes.txt", "one\n");
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "e1",
            "Edit",
            json!({ "path": "notes.txt", "old_string": "one", "new_string": "two" }),
        )])),
        Turn::Events(script_text("Done.")),
    ]));
    let handle = session(&dir, provider, Mode::Auto);
    let mut rx = handle.subscribe();

    handle
        .send(Command::SendMessage {
            text: "fix it".into(),
            attachments: vec!["notes.txt".into()],
        })
        .await
        .unwrap();
    let events = until(&mut rx, is_turn_over).await;

    // Refused for "not read in this session" would be a rejection; the edit
    // landing is the proof that the attachment registered the file.
    assert!(
        !events.iter().any(|e| matches!(
            e,
            AgentEvent::ToolCallRejected { .. } | AgentEvent::ToolCallFailed { .. }
        )),
        "{events:?}"
    );
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::FileChanged { .. })));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.txt")).unwrap(),
        "two\n"
    );
}

#[tokio::test]
async fn an_external_attached_file_passes_its_path_without_reading_contents() {
    let dir = TempProject::new();
    let elsewhere = TempProject::new();
    let external_file = elsewhere.write("Downloads/Telegram Desktop/report.txt", "SECRET_BODY\n");
    let external_dir = elsewhere.path().join("Downloads/Telegram Desktop");
    let missing_file = elsewhere.path().join("Downloads/missing.txt");

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "e1",
            "Edit",
            json!({
                "path": external_file.to_str().unwrap(),
                "old_string": "SECRET_BODY",
                "new_string": "CHANGED"
            }),
        )])),
        Turn::Events(script_text("Need to read it first.")),
    ]));
    let handle = session(&dir, provider.clone(), Mode::Auto);
    let mut rx = handle.subscribe();
    handle.send(Command::SetBypass { on: true }).await.unwrap();
    until(
        &mut rx,
        |e| matches!(e, AgentEvent::StateChanged { state } if state.bypass),
    )
    .await;

    handle
        .send(Command::SendMessage {
            text: "use these".into(),
            attachments: vec![
                external_file.to_str().unwrap().into(),
                external_dir.to_str().unwrap().into(),
                missing_file.to_str().unwrap().into(),
            ],
        })
        .await
        .unwrap();
    let events = until(&mut rx, is_turn_over).await;

    let first_user = &provider.seen.lock().unwrap()[0].messages[0];
    let prompt_text = first_user
        .content
        .iter()
        .filter_map(|b| match b {
            yaca_core::message::ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");

    let expected_file = external_file
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    let expected_dir = external_dir
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    assert!(
        prompt_text.contains(&format!("- {expected_file}\n")),
        "{prompt_text}"
    );
    assert!(
        prompt_text.contains(&format!("- {expected_dir}\n")),
        "{prompt_text}"
    );
    assert!(
        prompt_text.contains("missing.txt (not found)\n"),
        "{prompt_text}"
    );
    assert!(
        !prompt_text.contains("SECRET_BODY"),
        "file contents must not be loaded into context"
    );

    // External non-image attachments were not read into context, so Edit still
    // enforces read-before-edit rather than treating them as already read.
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::ToolCallRejected { reason, .. } if reason.contains("was not read in this session")
    )));
    assert_eq!(
        std::fs::read_to_string(&external_file).unwrap(),
        "SECRET_BODY\n"
    );
}
