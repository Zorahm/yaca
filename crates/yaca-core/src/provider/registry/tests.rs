use super::*;
use crate::testutil::TempDir;
use crate::usage::unknown_model;

fn spec(protocol: Protocol) -> ProviderSpec {
    ProviderSpec {
        id: "gateway".into(),
        display_name: "Gateway".into(),
        protocol,
        base_url: "https://gate.example.com/".into(),
        headers: BTreeMap::new(),
        models: vec![],
        openrouter_routing: None,
        priority_paygo: false,
    }
}

#[test]
fn custom_model_edits_and_sources_survive_disk_and_repeated_merges() {
    use crate::usage::{ModelFacts, Pricing};
    let dir = TempDir::new();
    let mut edited = unknown_model("private/model");
    edited.overrides = Some(ModelFacts {
        max_output: Some(200_000),
        input_price: Some(0.15),
        cache_read: Some(0.01),
        supports_effort: Some(true),
        ..Default::default()
    });
    edited.supported_parameters = Some(vec!["tools".into()]);
    edited.by_hand = true;
    edited.enabled = false;
    edited.apply_overrides();
    let mut gateway = spec(Protocol::OpenAi);
    gateway.models = vec![edited.clone()];
    let mut providers = Providers::default();
    providers.put(gateway);
    providers.save(dir.path()).unwrap();
    let saved = Providers::load(dir.path())
        .unwrap()
        .get("gateway")
        .unwrap()
        .models
        .clone();
    assert_eq!(saved[0], edited);

    let mut fresh = unknown_model("private/model");
    fresh.pricing = Pricing::new(1.0, 3.0);
    fresh.fetched = Some(ModelFacts {
        max_output: Some(8192),
        pricing: Some(fresh.pricing),
        ..Default::default()
    });
    let mut models = vec![fresh];
    crate::provider::models::keep_hand_edits(&saved, &mut models);
    crate::provider::models::keep_hand_edits(&saved, &mut models);
    assert_eq!(models[0].pricing, Pricing::new(0.15, 3.0));
    assert_eq!(models[0].max_output, 200_000);
    assert_eq!(models[0].fetched.as_ref().unwrap().max_output, Some(8192));
    assert_eq!(
        models[0].fetched.as_ref().unwrap().pricing.unwrap().input,
        1.0
    );
    assert_eq!(models[0].cache_read, Some(0.01));
    assert_eq!(models[0].supported_parameters, edited.supported_parameters);
    assert!(!models[0].enabled);
}

#[test]
fn changing_the_endpoint_invalidates_the_poll_but_renaming_does_not() {
    let mut providers = Providers::default();
    let mut gateway = spec(Protocol::OpenAi);
    providers.put(gateway.clone());
    providers.polls.insert(
        gateway.id.clone(),
        ProviderPoll {
            checked_at: 1,
            error: None,
        },
    );
    gateway.display_name = "Renamed".into();
    providers.put(gateway.clone());
    assert!(providers.polls.contains_key(&gateway.id));
    gateway.base_url = "http://localhost:8080".into();
    providers.put(gateway.clone());
    assert!(!providers.polls.contains_key(&gateway.id));
}

#[test]
fn a_missing_file_gives_both_presets() {
    let dir = TempDir::new();
    let providers = Providers::load(dir.path()).unwrap();
    assert!(providers.get(ANTHROPIC_ID).is_some());

    // The OpenAI shape is the second one, and it arrives without models: they come from
    // `/v1/models`, not from a list written here by eye.
    let openai = providers.get(OPENAI_ID).unwrap();
    assert_eq!(openai.protocol, Protocol::OpenAi);
    assert!(openai.models.is_empty());
    assert!(openai.needs_key());
}

#[test]
fn loading_updates_old_guesses_but_preserves_reported_and_manual_windows() {
    use crate::usage::ContextSource;
    let dir = TempDir::new();
    let mut provider = spec(Protocol::OpenAi);
    provider.models = vec![
        unknown_model("guess"),
        unknown_model("reported"),
        unknown_model("manual"),
    ];
    for model in &mut provider.models {
        model.context_max = 128_000;
    }
    provider.models[1].context_source = ContextSource::ProviderReported;
    provider.models[2].context_source = ContextSource::Hand;
    let mut providers = Providers::default();
    providers.put(provider);
    providers.save(dir.path()).unwrap();
    let loaded = Providers::load(dir.path()).unwrap();
    let models = &loaded.get("gateway").unwrap().models;
    assert_eq!(models[0].context_max, 1_000_000);
    assert_eq!(models[1].context_max, 128_000);
    assert_eq!(models[2].context_max, 128_000);
}

#[test]
fn a_preset_without_models_honestly_refuses_to_be_chosen() {
    // While the list is empty there is nothing to talk to — and that is an error, not silence.
    assert!(ProviderSpec::openai().resolve_model("gpt-5").is_err());
}

#[test]
fn both_presets_are_not_removed() {
    let mut providers = Providers::default();
    assert!(providers.remove(ANTHROPIC_ID).is_err());
    assert!(providers.remove(OPENAI_ID).is_err());
}

#[test]
fn a_broken_file_stops_the_load_instead_of_falling_back_to_defaults() {
    let dir = TempDir::new();
    dir.write(FILE, "{ not json");
    assert!(Providers::load(dir.path()).is_err());
}

#[test]
fn a_provider_from_the_file_stays_in_the_list() {
    let dir = TempDir::new();
    dir.write(
        FILE,
        r#"{"list":[{"id":"gateway","displayName":"Gateway",
           "protocol":"openai","baseUrl":"https://gate.example.com","models":[]}]}"#,
    );
    let providers = Providers::load(dir.path()).unwrap();
    assert!(providers.get(ANTHROPIC_ID).is_some());
    assert!(providers.get(OPENAI_ID).is_some());
    assert_eq!(providers.get("gateway").unwrap().protocol, Protocol::OpenAi);
    // A custom gateway stays where the file's author put it: the presets
    // arrive after it, not in front.
    assert_eq!(providers.list[0].id, "gateway");
}

#[test]
fn the_list_survives_a_save() {
    let dir = TempDir::new();
    let mut providers = Providers::default();
    providers.put(spec(Protocol::OpenAi));
    providers.save(dir.path()).unwrap();

    assert_eq!(Providers::load(dir.path()).unwrap(), providers);
}

#[test]
fn the_key_goes_into_the_header_and_not_into_the_file() {
    let mut s = spec(Protocol::OpenAi);
    s.headers.insert("x-title".into(), "Yaca".into());
    let headers = s.headers_for(Some("sk-live"));

    assert!(headers.contains(&("authorization".into(), "Bearer sk-live".into())));
    assert!(headers.contains(&("x-title".into(), "Yaca".into())));
    // The key is not in the description in any form.
    assert!(!serde_json::to_string(&s).unwrap().contains("sk-live"));
}

#[test]
fn an_own_header_overrides_the_protocol_default() {
    let mut s = spec(Protocol::Anthropic);
    s.headers.insert("x-api-key".into(), "static-token".into());
    let headers = s.headers_for(None);

    assert!(headers.contains(&("x-api-key".into(), "static-token".into())));
    assert!(!s.needs_key());
}

#[test]
fn without_a_placeholder_no_key_is_needed() {
    let mut s = spec(Protocol::OpenAi);
    s.headers.insert("authorization".into(), String::new());
    assert!(!s.needs_key());
}

/// No key is not a refusal (§10): the header that waits for one is left out,
/// and the server decides. A local one never asks.
#[test]
fn a_header_waiting_for_a_key_is_left_out_without_one() {
    let s = spec(Protocol::OpenAi);
    assert!(s.needs_key());
    for key in [None, Some("   ")] {
        let headers = s.headers_for(key);
        assert!(
            headers.iter().all(|(name, _)| name != "authorization"),
            "{headers:?}"
        );
        assert!(headers.iter().any(|(name, _)| name == "content-type"));
    }
}

#[test]
fn a_model_not_in_the_list_is_an_error() {
    let mut s = spec(Protocol::OpenAi);
    s.models = vec![ModelInfo {
        id: "qwen3-coder".into(),
        provider_id: "gateway".into(),
        display_name: "Qwen3 Coder".into(),
        context_max: 256_000,
        max_output: 32_000,
        ..crate::usage::unknown_model("qwen3-coder")
    }];

    // Another provider's model is not silently substituted, it is rejected.
    assert!(s.resolve_model("claude-opus-5").is_err());
    // A provider's own model stays itself.
    assert_eq!(s.resolve_model("qwen3-coder").unwrap(), "qwen3-coder");
    // An empty string picks the first one.
    assert_eq!(s.resolve_model("").unwrap(), "qwen3-coder");
}

#[test]
fn a_provider_without_models_cannot_be_chosen() {
    assert!(spec(Protocol::OpenAi).resolve_model("anything").is_err());
}

#[test]
fn a_file_written_before_the_model_field_is_still_read() {
    let dir = TempDir::new();
    dir.write(
        FILE,
        r#"{"active":"ollama","list":[{"id":"ollama","displayName":"Ollama",
           "protocol":"openai","baseUrl":"http://localhost:11434","models":[
             {"id":"qwen3-coder","displayName":"Qwen3","contextMax":256000,
              "maxOutput":32000,"pricing":{"input":0,"output":0},
              "supportsEffort":false}]}]}"#,
    );

    // An update must not break someone else's setting: a broken file here
    // stops the launch, and a new field is no reason for that.
    let providers = Providers::load(dir.path()).unwrap();
    let model = &providers.get("ollama").unwrap().models[0];
    assert_eq!(model.id, "qwen3-coder");
    assert!(!model.supports_thinking, "a silent file means «no»");
}

#[test]
fn a_trailing_slash_in_the_address_is_not_doubled() {
    assert_eq!(
        spec(Protocol::OpenAi).endpoint("/v1/chat/completions"),
        "https://gate.example.com/v1/chat/completions"
    );
}

#[test]
fn removing_a_provider_takes_it_off_the_list() {
    let mut providers = Providers::default();
    providers.put(spec(Protocol::OpenAi));
    assert!(providers.get("gateway").is_some());
    providers.remove("gateway").unwrap();
    assert!(providers.get("gateway").is_none());
}

#[test]
fn finding_a_model_and_all_models() {
    let mut providers = Providers::default();
    let mut s = spec(Protocol::OpenAi);
    s.models = vec![unknown_model("qwen3-coder")];
    providers.put(s);

    let (p, m) = providers.find_by_model("qwen3-coder").unwrap();
    assert_eq!(p.id, "gateway");
    assert_eq!(m.id, "qwen3-coder");

    let all = providers.all_models();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].provider_id, "gateway");
}

/// Configured means the address answered with its models (§10). A preset
/// has not been asked anything yet, so it offers none.
#[test]
fn a_preset_comes_without_models() {
    let providers = Providers::default();
    assert!(providers.all_models().is_empty());
}

#[test]
fn presets_are_all_there_by_id() {
    let ids: Vec<_> = Providers::default()
        .list
        .into_iter()
        .map(|p| p.id)
        .collect();
    assert_eq!(
        ids,
        [
            "openai",
            "chatgpt",
            "anthropic",
            "google",
            "openrouter",
            "deepseek",
            "zai",
            "decision",
            "google-vertex",
            "yandex-ai-studio"
        ]
    );
    assert!(ids.iter().all(|id| is_preset(id)));
    assert!(!is_preset("gateway"));
    // The two the rest of the core names directly.
    assert_eq!(ProviderSpec::openai().id, OPENAI_ID);
    assert_eq!(ProviderSpec::anthropic().id, ANTHROPIC_ID);
}

/// A file saved when there were two presets gains the rest on the next load,
/// and what it already said about its own stays said.
#[test]
fn a_file_from_before_a_preset_existed_gains_it_at_the_end() {
    let dir = TempDir::new();
    dir.write(
        FILE,
        r#"{"list":[
            {"id":"anthropic","displayName":"Anthropic","protocol":"anthropic",
             "baseUrl":"https://proxy.example.com","models":[]},
            {"id":"openai","displayName":"OpenAI","protocol":"openai",
             "baseUrl":"https://api.openai.com","models":[]}]}"#,
    );
    let providers = Providers::load(dir.path()).unwrap();

    let ids: Vec<_> = providers.list.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "anthropic",
            "openai",
            "chatgpt",
            "google",
            "openrouter",
            "deepseek",
            "zai",
            "decision",
            "google-vertex",
            "yandex-ai-studio"
        ]
    );
    assert_eq!(
        providers.get(ANTHROPIC_ID).unwrap().base_url,
        "https://proxy.example.com"
    );
}

#[test]
fn the_protocol_path_goes_under_v1() {
    let s = spec(Protocol::OpenAi);
    assert_eq!(s.api("/models"), "https://gate.example.com/v1/models");
    // OpenRouter: a path of its own, and no version in it.
    let mut s = spec(Protocol::OpenAi);
    s.base_url = "https://openrouter.ai/api".into();
    assert_eq!(
        s.api("/chat/completions"),
        "https://openrouter.ai/api/v1/chat/completions"
    );
}

#[test]
fn an_address_that_names_its_version_is_not_given_another() {
    let mut s = spec(Protocol::OpenAi);
    for (base, expected) in [
        // Google AI Studio and z.ai: the version is not `v1`, and not last.
        (
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "https://generativelanguage.googleapis.com/v1beta/openai/models",
        ),
        (
            "https://api.z.ai/api/coding/paas/v4/",
            "https://api.z.ai/api/coding/paas/v4/models",
        ),
        // The base URL pasted with its `/v1` on.
        (
            "https://api.openai.com/v1",
            "https://api.openai.com/v1/models",
        ),
        // A version in the host is not a version of the path.
        ("https://v2.example.com", "https://v2.example.com/v1/models"),
        // Nor is a word that only starts like one.
        (
            "https://example.com/vendor",
            "https://example.com/vendor/v1/models",
        ),
    ] {
        s.base_url = base.into();
        assert_eq!(s.api("/models"), expected);
    }
}

/// The place the router's small model lives. It is a ready entry, and it must
/// not demand a key before it can be used: a local server never asks for one.
#[test]
fn the_decision_preset_is_a_keyless_decision_protocol_slot() {
    let providers = Providers::default();
    let decision = providers.get(DECISION_ID).expect("the Decision preset");

    assert_eq!(decision.protocol, Protocol::Decision);
    assert!(!decision.needs_key());
    // The protocol's `Bearer {key}` is overridden to nothing, so no credential
    // goes out — not even a half-filled `Bearer ` — which is how the rest of
    // the core writes a keyless server down.
    assert!(decision
        .headers_for(None)
        .iter()
        .all(|(name, value)| name != "authorization" || value.is_empty()));
    assert!(decision
        .headers_for(None)
        .iter()
        .any(|(name, value)| name == "accept" && value == "application/json"));
    assert!(is_preset(DECISION_ID));
    // The preset cannot be deleted: the next load would put it back.
    let mut providers = providers;
    assert!(providers.remove(DECISION_ID).is_err());
}

#[test]
fn decision_protocol_providers_and_decision_models_are_skipped_by_default_chat_resolve() {
    let mut custom_decision = spec(Protocol::Decision);
    custom_decision.id = "jev-cloud".into();
    custom_decision.models = vec![unknown_model("jev-2b")];

    let mut mixed = spec(Protocol::OpenAi);
    mixed.id = "ollama".into();
    let mut mixed_decision = unknown_model("jev-local");
    mixed_decision.decision = true;
    mixed.models = vec![mixed_decision, unknown_model("qwen3-coder")];

    let providers = Providers {
        polls: Default::default(),
        list: vec![custom_decision, mixed],
    };

    let (picked, model) = providers.resolve("", "").unwrap();
    assert_eq!(picked.id, "ollama");
    assert_eq!(model, "qwen3-coder");

    // `all_models` stamps `decision = true` on every model from a Decision-protocol provider.
    let all = providers.all_models();
    assert!(all.iter().find(|m| m.id == "jev-2b").unwrap().decision);
    assert!(all.iter().find(|m| m.id == "jev-local").unwrap().decision);
    assert!(!all.iter().find(|m| m.id == "qwen3-coder").unwrap().decision);
}

#[test]
fn manual_price_survives_discovery_without_freezing_capabilities() {
    let mut saved = unknown_model("model");
    saved.pricing = crate::usage::Pricing::new(3.0, 12.0);
    saved.pricing_by_hand = true;
    let mut refreshed = unknown_model("model");
    refreshed.context_max = 42_000;
    refreshed.context_source = crate::usage::ContextSource::ProviderReported;
    let mut models = vec![refreshed];
    crate::provider::models::keep_hand_edits(&[saved], &mut models);
    assert_eq!(models[0].pricing.input, 3.0);
    assert_eq!(models[0].pricing.output, 12.0);
    assert_eq!(models[0].context_max, 42_000);
    assert!(models[0].pricing_by_hand);
}

#[test]
fn an_output_cap_typed_by_hand_survives_discovery() {
    // The bug the panel kept reporting: a maximum output typed in by hand was
    // back to the provider's number at the next poll, because nothing recorded
    // that it was an edit.
    let mut saved = unknown_model("model");
    saved.max_output = 393_216;
    saved.overrides = Some(crate::usage::ModelFacts {
        max_output: Some(393_216),
        ..Default::default()
    });
    let mut refreshed = unknown_model("model");
    refreshed.context_max = 1_048_576;
    refreshed.context_source = crate::usage::ContextSource::ProviderReported;
    let mut models = vec![refreshed];

    crate::provider::models::keep_hand_edits(&[saved], &mut models);

    assert_eq!(models[0].max_output, 393_216);
    assert_eq!(models[0].context_max, 1_048_576);
    // Both sources are kept: the edit, and the answer under it.
    assert_eq!(
        models[0].overrides.as_ref().and_then(|o| o.max_output),
        Some(393_216)
    );
    assert_eq!(
        models[0].fetched.as_ref().and_then(|f| f.context_max),
        Some(1_048_576)
    );
}

#[test]
fn a_model_switched_off_stays_switched_off_and_out_of_the_switcher() {
    let mut saved = unknown_model("hidden");
    saved.enabled = false;
    let mut models = vec![unknown_model("hidden"), unknown_model("shown")];

    crate::provider::models::keep_hand_edits(&[saved], &mut models);

    assert!(!models[0].enabled);
    assert!(models[1].enabled);
    let providers = Providers {
        polls: Default::default(),
        list: vec![ProviderSpec {
            models: models.clone(),
            ..spec(Protocol::OpenAi)
        }],
    };
    let all = providers.all_models();
    let ids: Vec<&str> = all.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["shown"]);
}

#[test]
fn a_row_written_by_hand_that_the_provider_never_lists_is_kept() {
    let mut hand = unknown_model("mine");
    hand.by_hand = true;
    let mut models = vec![unknown_model("theirs")];

    crate::provider::models::keep_hand_edits(&[hand], &mut models);

    assert!(models.iter().any(|m| m.id == "mine"));
    assert!(!models[0].by_hand);
}

#[test]
fn a_context_window_from_before_the_three_states_is_read_as_an_edit() {
    // `providers.json` written by an older build marks a hand edit only by
    // `context_source: hand`; the number beside it is the edit.
    let mut saved = unknown_model("model");
    saved.context_max = 750_000;
    saved.context_source = crate::usage::ContextSource::Hand;
    let mut refreshed = unknown_model("model");
    refreshed.context_max = 1_000_000;
    refreshed.context_source = crate::usage::ContextSource::ProviderReported;
    let mut models = vec![refreshed];

    crate::provider::models::keep_hand_edits(&[saved], &mut models);

    assert_eq!(models[0].context_max, 750_000);
    assert_eq!(models[0].context_source, crate::usage::ContextSource::Hand);
    assert_eq!(
        models[0].fetched.as_ref().and_then(|f| f.context_max),
        Some(1_000_000)
    );
}

#[test]
fn capitalized_header_overrides_protocol_default_and_clears_needs_key() {
    let mut custom = spec(Protocol::OpenAi);
    custom
        .headers
        .insert("Authorization".into(), "Basic abc123".into());

    assert!(!custom.needs_key());
    let headers = custom.headers_for(Some("sk-ignored"));
    assert!(headers
        .iter()
        .any(|(k, v)| k == "authorization" && v == "Basic abc123"));
    assert!(!headers.iter().any(|(_, v)| v.contains("sk-ignored")));
}

#[test]
fn resolve_with_empty_provider_and_model_skips_all_disabled_providers() {
    let mut first = spec(Protocol::OpenAi);
    first.id = "first".into();
    let mut disabled = unknown_model("off");
    disabled.enabled = false;
    first.models = vec![disabled];

    let mut second = spec(Protocol::OpenAi);
    second.id = "second".into();
    second.models = vec![unknown_model("on")];

    let providers = Providers {
        polls: Default::default(),
        list: vec![first, second],
    };

    let (picked, model) = providers.resolve("", "").unwrap();
    assert_eq!(picked.id, "second");
    assert_eq!(model, "on");
}

#[test]
fn chatgpt_preset_is_keyless_and_flagged_as_subscription() {
    let providers = Providers::default();
    let chatgpt = providers.get(CHATGPT_ID).expect("the ChatGPT preset");
    assert_eq!(chatgpt.protocol, Protocol::OpenAi);
    assert!(chatgpt.is_chatgpt_subscription());
    assert!(!chatgpt.needs_key());
    assert!(is_preset(CHATGPT_ID));
    assert!(!providers.get(OPENAI_ID).unwrap().is_chatgpt_subscription());
}

#[test]
fn cloud_presets_keep_manual_vertex_entry_and_never_store_secrets() {
    let dir = TempDir::new();
    dir.write(
        FILE,
        r#"{"list":[{"id":"vertex","displayName":"Vertex","protocol":"openai",
           "baseUrl":"https://aiplatform.googleapis.com/v1/projects/my-proj/locations/global/endpoints/openapi",
           "headers":{"authorization":"","x-goog-api-key":"{key}"},"models":[]}]}"#,
    );
    let providers = Providers::load(dir.path()).unwrap();
    assert_eq!(providers.list[0].id, "vertex");
    let vertex = providers.get(GOOGLE_VERTEX_ID).expect("Google Vertex preset");
    assert_eq!(vertex.protocol, Protocol::OpenAi);
    assert!(vertex.needs_key());
    assert!(!providers.get(GOOGLE_VERTEX_ID).unwrap().headers_for(Some("AIza-live")).iter().any(|(k, _)| k == "authorization"));
    let yandex = providers.get(YANDEX_AI_STUDIO_ID).expect("Yandex AI Studio preset");
    assert_eq!(yandex.protocol, Protocol::OpenAi);
    assert!(yandex.needs_key());
    let serialized = serde_json::to_string(&providers).unwrap();
    assert!(!serialized.contains("AIza-live"));
    assert!(serialized.contains("{key}"));
}
