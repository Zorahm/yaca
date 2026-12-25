//! CLI commands for OpenAI "Sign in with ChatGPT" (ChatGPT plan usage).

use anyhow::Result;
use clap::Subcommand;
use tokio_util::sync::CancellationToken;
use yaca_core::provider::chatgpt_oauth;
use yaca_core::provider::registry;

#[derive(Subcommand, Debug)]
pub enum Action {
    /// Sign in with a ChatGPT account via the system browser (OAuth 2.0 + PKCE).
    Login {
        /// Reauthorize an existing profile by ID instead of registering a new one.
        #[arg(long, value_name = "PROFILE_ID")]
        profile: Option<String>,
    },
    /// Show saved ChatGPT profiles and the active selection without exposing tokens.
    Status,
    /// Set the active ChatGPT profile by ID.
    Use { profile_id: String },
    /// Sign out a ChatGPT profile (revokes refresh token remotely when supported).
    Logout {
        /// Profile ID to log out. Defaults to the active profile.
        #[arg(long, value_name = "PROFILE_ID")]
        profile: Option<String>,
    },
}

pub async fn run(action: Action) -> Result<()> {
    let dir = registry::config_dir()?;
    match action {
        Action::Login { profile } => {
            let cancel = CancellationToken::new();
            let cancel_sig = cancel.clone();
            tokio::spawn(async move {
                let _ = tokio::signal::ctrl_c().await;
                cancel_sig.cancel();
            });
            println!("Opening browser for ChatGPT sign-in... (press Ctrl+C to cancel)");
            let status = chatgpt_oauth::sign_in(
                &dir,
                profile.as_deref(),
                cancel,
                chatgpt_oauth::open_in_browser,
            )
            .await?;
            print_status(&status);
        }
        Action::Status => {
            let status = chatgpt_oauth::status(&dir)?;
            print_status(&status);
        }
        Action::Use { profile_id } => {
            let status = chatgpt_oauth::set_active_profile(&dir, &profile_id)?;
            print_status(&status);
        }
        Action::Logout { profile } => {
            let status = chatgpt_oauth::status(&dir)?;
            let target = profile
                .or(status.active_profile_id)
                .ok_or_else(|| anyhow::anyhow!("no active ChatGPT profile to sign out"))?;
            let result = chatgpt_oauth::logout(&dir, &target).await?;
            if result.remote_revoked {
                println!("Signed out and confirmed remote token revocation.");
            } else {
                println!("Signed out locally. Remote token revocation was not confirmed.");
            }
            print_status(&result.status);
        }
    }
    Ok(())
}

fn print_status(status: &chatgpt_oauth::ChatGptAuthStatus) {
    if status.profiles.is_empty() {
        println!("No ChatGPT profiles saved.");
        return;
    }
    for p in &status.profiles {
        let active = if status.active_profile_id.as_deref() == Some(p.id.as_str()) {
            "*"
        } else {
            " "
        };
        let state = if p.signed_in { "signed in" } else { "signed out" };
        let label = p
            .email
            .as_deref()
            .or(p.name.as_deref())
            .or(p.sub.as_deref())
            .unwrap_or("(unnamed)");
        println!("{active} {}  {state:<10}  {label}  [client_id={}]", p.id, p.client_id);
    }
}
