//! What the page tells the engine as it goes: where it is, whether it is
//! loading, what it logged, and the dialogs nobody is there to answer.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use serde_json::{json, Value};
use tauri::Url;
use tokio::sync::mpsc;

use super::cdp::{Cdp, Event};
use super::Shared;
use crate::browser::engine::{PageError, LOAD_LIMIT};
use crate::browser::logs::{console_text, NetworkEntry};

/// Runs until the webview goes, which drops the last sender.
pub(crate) async fn follow(
    shared: Weak<Shared>,
    cdp: Cdp,
    mut events: mpsc::UnboundedReceiver<Event>,
) {
    let mut document = None;
    let popup_inflight = Arc::new(AtomicUsize::new(0));
    while let Some((name, params)) = events.recv().await {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let main = shared
            .main_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let is_main = |frame: &Value| frame.as_str() == Some(main.as_str());
        match name {
            "Page.frameNavigated" => {
                let frame = &params["frame"];
                if frame.get("parentId").is_some_and(|p| !p.is_null()) {
                    continue;
                }
                if let Some(id) = frame["id"].as_str() {
                    *shared.main_frame.lock().unwrap_or_else(|e| e.into_inner()) = id.to_string();
                }
                let url = format!(
                    "{}{}",
                    frame["url"].as_str().unwrap_or_default(),
                    frame["urlFragment"].as_str().unwrap_or_default()
                );
                *shared.world.lock().unwrap_or_else(|e| e.into_inner()) = None;
                {
                    let mut location = shared.location.lock().unwrap_or_else(|e| e.into_inner());
                    if frame.get("unreachableUrl").is_some() || url.starts_with("chrome-error:") {
                        if location.error.is_none() {
                            location.error = Some(PageError::Network);
                            if let Some(url) = frame["unreachableUrl"].as_str() {
                                location.url = url.to_string();
                            }
                        }
                    } else {
                        if location.url != url {
                            location.title.clear();
                            location.favicon = None;
                        }
                        location.url = url;
                        location.error = None;
                    }
                }
                spawn_history(&shared, &cdp);
            }
            "Page.navigatedWithinDocument" if is_main(&params["frameId"]) => {
                shared
                    .location
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .url = params["url"].as_str().unwrap_or_default().into();
                spawn_history(&shared, &cdp);
            }
            "Page.frameStartedLoading" if is_main(&params["frameId"]) => {
                shared.started.fetch_add(1, Ordering::SeqCst);
                shared
                    .location
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .loading = true;
                shared.changed();
            }
            "Page.frameStoppedLoading" if is_main(&params["frameId"]) => {
                shared.stopped.send_replace(shared.started.load(Ordering::SeqCst));
                shared
                    .location
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .loading = false;
                shared.changed();
            }
            "Fetch.requestPaused" => {
                let is_doc = params["resourceType"] == "Document";
                let is_top = is_doc && is_main(&params["frameId"]);
                tokio::spawn(intercept(shared, cdp.clone(), params, is_doc, is_top));
            }
            "Page.javascriptDialogOpening" => {
                // Never auto-confirm `confirm`, `beforeunload`, or `prompt`, and never
                // auto-accept while paused/user-controlled. Answering `accept: false`
                // prevents modal dialogs from deadlocking CDP while refusing confirmations.
                let kind = params["type"].as_str().unwrap_or("alert").to_string();
                let message = params["message"].as_str().unwrap_or_default().to_string();
                let user_driving = shared.browser.upgrade().is_some_and(|b| {
                    b.paused.load(Ordering::SeqCst) || b.taken.load(Ordering::SeqCst)
                });
                let accept = kind == "alert" && !user_driving;
                let cdp = cdp.clone();
                tokio::spawn(async move {
                    let _ = cdp
                        .call("Page.handleJavaScriptDialog", json!({ "accept": accept }))
                        .await;
                    shared.logs.note(format!(
                        "A {kind} dialog appeared and was {}: \"{message}\"",
                        if accept { "accepted" } else { "dismissed" },
                    ));
                });
            }
            "Runtime.executionContextsCleared" => {
                *shared.world.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            "Runtime.consoleAPICalled" => {
                let args = params["args"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let level = params["type"].as_str().unwrap_or("log");
                shared.logs.console(level, console_text(args));
                if matches!(level, "error" | "assert") {
                    shared.changed();
                }
            }
            "Runtime.exceptionThrown" => {
                let details = &params["exceptionDetails"];
                let text = details["exception"]["description"]
                    .as_str()
                    .or_else(|| details["text"].as_str())
                    .unwrap_or("an exception");
                shared.logs.console("exception", text.to_string());
                shared.changed();
            }
            "Network.requestWillBeSent" => {
                let kind = params["type"].as_str().unwrap_or("Other");
                if kind == "Document" && is_main(&params["frameId"]) {
                    shared.logs.new_page();
                    document = Some((
                        params["requestId"].as_str().unwrap_or_default().to_string(),
                        params["request"]["url"].as_str().unwrap_or_default().to_string(),
                    ));
                    shared.changed();
                }
                shared.logs.request(NetworkEntry {
                    id: params["requestId"].as_str().unwrap_or_default().into(),
                    method: params["request"]["method"].as_str().unwrap_or("GET").into(),
                    url: params["request"]["url"].as_str().unwrap_or_default().into(),
                    kind: kind.into(),
                    status: None,
                    failed: None,
                });
            }
            "Network.responseReceived" => {
                let status = params["response"]["status"].as_u64().unwrap_or(0);
                shared.logs.response(
                    params["requestId"].as_str().unwrap_or_default(),
                    u16::try_from(status).unwrap_or(0),
                );
            }
            "Network.loadingFailed" => {
                let why = if params["canceled"].as_bool() == Some(true) {
                    "canceled".to_string()
                } else {
                    params["errorText"].as_str().unwrap_or("failed").to_string()
                };
                shared
                    .logs
                    .failure(params["requestId"].as_str().unwrap_or_default(), why.clone());
                if let Some((_, url)) = document.as_ref().filter(|(id, _)| params["requestId"] == id.as_str()) {
                    if why != "canceled" && why != "net::ERR_ABORTED" {
                        fail(&shared, url, classify(&why));
                    }
                }
            }
            "yaca.title" => {
                shared
                    .location
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .title = params["title"].as_str().unwrap_or_default().into();
                shared.changed();
            }
            "yaca.zoom" => {
                if let Some(percent) = params["percent"].as_u64() {
                    shared
                        .location
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .zoom = percent as u32;
                    shared.changed();
                }
            }
            "yaca.favicon" => {
                {
                    let mut location = shared.location.lock().unwrap_or_else(|e| e.into_inner());
                    if location.url != params["url"] {
                        continue;
                    }
                    location.favicon = params["icon"].as_str().map(str::to_string);
                }
                shared.changed();
            }
            "yaca.blocked" => {
                fail(&shared, params["url"].as_str().unwrap_or_default(), PageError::Policy);
            }
            "yaca.open" => {
                if let (Some(browser), Some(url)) = (shared.browser.upgrade(), params["url"].as_str()) {
                    // Cap concurrent/queued popups so `window.open()` floods cannot starve `browser.calls`.
                    if popup_inflight.fetch_add(1, Ordering::SeqCst) >= 2 {
                        popup_inflight.fetch_sub(1, Ordering::SeqCst);
                        shared.logs.note("Blocked popup due to too many simultaneous popups.".into());
                        continue;
                    }
                    let agent = params["agent"].as_bool() == Some(true);
                    let url = url.to_string();
                    let inflight = popup_inflight.clone();
                    tokio::spawn(async move {
                        struct InfligtDrop(Arc<AtomicUsize>);
                        impl Drop for InfligtDrop {
                            fn drop(&mut self) {
                                self.0.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                        let _drop_guard = InfligtDrop(inflight);
                        let Ok(_turn) = browser.calls.try_lock() else {
                            return;
                        };
                        let paused = browser.paused.load(Ordering::SeqCst);
                        let taken = browser.taken.load(Ordering::SeqCst);
                        if !should_open_popup(&url, agent, paused, taken) {
                            return;
                        }
                        let _busy = agent.then(|| browser.busy());
                        if browser.new_tab().is_ok() {
                            browser.apply().await;
                            if let Ok(engine) = browser.engine().await {
                                let _ = engine.navigate(&url, LOAD_LIMIT).await;
                            }
                        }
                    });
                }
            }
            "yaca.download" => {
                shared.logs.note(format!(
                    "The page tried to download {}; downloads are blocked in this browser.",
                    params["url"].as_str().unwrap_or("a file")
                ));
            }
            _ => {}
        }
    }
}

/// Whether there is a page behind or ahead, which the column's arrows show.
fn spawn_history(shared: &std::sync::Arc<Shared>, cdp: &Cdp) {
    let seq = shared.history_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let shared = shared.clone();
    let cdp = cdp.clone();
    tokio::spawn(async move {
        if let Ok(history) = cdp.call("Page.getNavigationHistory", json!({})).await {
            if shared.history_seq.load(Ordering::SeqCst) == seq {
                let at = history["currentIndex"].as_i64().unwrap_or(0);
                let count = history["entries"].as_array().map_or(0, Vec::len) as i64;
                let mut location = shared.location.lock().unwrap_or_else(|e| e.into_inner());
                location.can_go_back = at > 0;
                location.can_go_forward = at + 1 < count;
            }
        }
        shared.changed();
    });
}

pub(super) fn classify(error: &str) -> PageError {
    if error.contains("ERR_CERT") || error.contains("ERR_SSL") {
        PageError::Certificate
    } else if error.contains("ERR_BLOCKED") || error.contains("ERR_ACCESS_DENIED") {
        PageError::Policy
    } else {
        PageError::Network
    }
}

pub(super) fn fail(shared: &Shared, url: &str, error: PageError) {
    {
        let mut location = shared.location.lock().unwrap_or_else(|e| e.into_inner());
        // Chromium can send a generic loading failure after our policy denial.
        if location.error == Some(PageError::Policy) && location.url == url && !location.loading {
            return;
        }
        location.url = url.to_string();
        location.error = Some(error);
        location.title.clear();
        location.favicon = None;
        location.loading = false;
    }
    shared.stopped.send_replace(shared.started.load(Ordering::SeqCst));
    shared.changed();
}

async fn intercept(
    shared: std::sync::Arc<Shared>,
    cdp: Cdp,
    params: Value,
    is_doc: bool,
    is_top: bool,
) {
    let raw_url = params["request"]["url"].as_str().unwrap_or_default();
    let allowed = !is_doc || Url::parse(raw_url).ok().as_ref().is_some_and(crate::browser::allowed);
    let id = &params["requestId"];
    if allowed {
        let _ = cdp.call("Fetch.continueRequest", json!({ "requestId": id })).await;
    } else {
        if is_top {
            fail(&shared, raw_url, PageError::Policy);
        } else {
            shared.logs.note(format!("Blocked iframe navigation to {raw_url}."));
        }
        let _ = cdp.call("Fetch.failRequest", json!({ "requestId": id, "errorReason": "BlockedByClient" })).await;
    }
}

fn should_open_popup(url: &str, agent: bool, paused: bool, taken: bool) -> bool {
    // `wry` does not report user-initiation, so while paused only human-taken control may open tabs.
    if paused && (agent || !taken) {
        return false;
    }
    Url::parse(url).ok().as_ref().is_some_and(crate::browser::allowed)
}

#[cfg(test)]
mod tests {
    use super::should_open_popup;

    #[test]
    fn popup_requires_allowed_url_and_respects_pause_state() {
        assert!(should_open_popup("https://example.com/next", false, false, false));
        assert!(should_open_popup("https://example.com/next", true, false, false));
        assert!(!should_open_popup("https://example.com/next", true, true, false));
        assert!(!should_open_popup("https://example.com/next", true, true, true));
        assert!(!should_open_popup("https://example.com/next", false, true, false));
        assert!(should_open_popup("https://example.com/next", false, true, true));

        assert!(!should_open_popup("http://tauri.localhost/", false, false, false));
        assert!(!should_open_popup("file:///etc/passwd", false, false, false));
        assert!(!should_open_popup("javascript:alert(1)", false, false, false));
        assert!(!should_open_popup("not a url", false, false, false));
    }
}
