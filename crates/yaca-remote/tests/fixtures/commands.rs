//! Every core command a client can send to a running chat. The shapes that a
//! command carries (permission answers, question replies, form replies, modes,
//! efforts) are iterated from their lists, so each of their variants is sent.

use yaca_core::process::ProcessId;
use yaca_core::Command;

use crate::ids;
use crate::variants;

pub fn all() -> Vec<Command> {
    let mut commands = vec![
        Command::SendMessage {
            text: "Make greet() say hello to the world.".to_owned(),
            attachments: vec![],
        },
        Command::SendMessage {
            text: "Check this file too.".to_owned(),
            attachments: vec!["src/greet.rs".to_owned()],
        },
        Command::Cancel,
        Command::PreviewCheckpoint {
            id: ids::checkpoint(1),
        },
        Command::RestoreCheckpoint {
            id: ids::checkpoint(1),
        },
        Command::Compact,
        Command::EditSummary {
            text: "The greeting now says hello, world.".to_owned(),
        },
        Command::SetBypass { on: true },
        Command::SetBypass { on: false },
        Command::WatchProcess {
            id: Some(ProcessId(3)),
        },
        Command::WatchProcess { id: None },
        Command::StopProcess { id: ProcessId(3) },
        Command::ReadFileView {
            path: "src/greet.rs".to_owned(),
        },
        Command::CancelQueued { id: ids::queued(1) },
        Command::SearchFiles {
            query: "gre".to_owned(),
        },
        Command::SetModel {
            model: "model-0".to_owned(),
        },
        Command::ReconnectMcpServer {
            server: "filesystem".to_owned(),
        },
        Command::ApproveMcpServer {
            server: "notes".to_owned(),
        },
        Command::LoginMcpServer {
            server: "asana".to_owned(),
        },
        Command::LogoutMcpServer {
            server: "asana".to_owned(),
        },
        Command::RestartLspServer {
            server: "rust-analyzer".to_owned(),
        },
        Command::SetLspServerEnabled {
            server: "rust-analyzer".to_owned(),
            enabled: false,
        },
        Command::InstallLspServer {
            server: "pyright".to_owned(),
        },
        Command::ApproveProjectSettings,
        Command::ApproveSandboxManifest,
        Command::RejectSandboxManifest,
        Command::SetAutoCompact { on: false },
        Command::RevertHunk {
            path: "src/greet.rs".to_owned(),
            hunk_index: 0,
        },
        Command::UpdateTodos {
            items: crate::nested_panels::todo_items(),
        },
        Command::SetContract {
            contract: Some(yaca_core::TaskContract {
                goal: "Update greeting".to_owned(),
                scope: vec!["src/**".to_owned()],
                never: vec!["src/auth/**".to_owned()],
                constraints: Vec::new(),
                checks: vec![yaca_core::ContractCheck {
                    command: "cargo test".to_owned(),
                    cwd: None,
                    timeout_secs: None,
                }],
                criteria: Vec::new(),
            }),
        },
        Command::SetContract { contract: None },
        Command::StartVerify {
            prompt: Some("Check the login page".to_owned()),
            strict: false,
        },
        Command::AbortVerify,
        Command::ResolveVerifyPrompt {
            request_id: ids::request(50),
            reply: yaca_core::runtime_verify::VerifyPromptReply::RemoteDb {
                decision: yaca_core::runtime_verify::VerifyDbDecision::Shadow,
            },
        },
    ];

    commands.extend(
        variants::modes()
            .into_iter()
            .map(|mode| Command::SetMode { mode }),
    );
    commands.extend(
        variants::efforts()
            .into_iter()
            .map(|effort| Command::SetEffort { effort }),
    );
    commands.extend(variants::permission_answers().into_iter().map(|answer| {
        Command::AnswerPermission {
            request_id: ids::request(1),
            answer,
        }
    }));
    commands.extend(variants::question_replies().into_iter().map(|answer| {
        Command::AnswerQuestion {
            request_id: ids::request(2),
            answer,
        }
    }));
    commands.extend(variants::elicitation_replies().into_iter().map(|reply| {
        Command::AnswerElicitation {
            request_id: ids::request(3),
            reply,
        }
    }));
    commands
}
