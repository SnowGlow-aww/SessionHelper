//! 移植自 cc-switch（MIT）的 src-tauri/src/proxy/usage/reasoning.rs。
//!
//! Read explicit reasoning settings while respecting Claude's thinking switch.

use serde_json::Value;

pub(crate) fn reasoning_effort(body: &Value) -> Option<String> {
    match body.pointer("/thinking/type").and_then(Value::as_str) {
        Some("disabled") => return Some("none".into()),
        // Claude can send an effort preference even when thinking is off.
        None if body.get("output_config").is_some()
            && !body
                .get("model")
                .and_then(Value::as_str)
                .is_some_and(adaptive_thinking_is_default) =>
        {
            return Some("none".into());
        }
        _ => {}
    }
    [
        "/reasoning/effort",
        "/reasoning_effort",
        "/output_config/effort",
        "/generationConfig/thinkingConfig/thinkingLevel",
        "/generation_config/thinking_config/thinking_level",
    ]
    .iter()
    .filter_map(|path| body.pointer(path).and_then(Value::as_str))
    .map(str::trim)
    .find(|effort| !effort.is_empty())
    .map(str::to_ascii_lowercase)
}

/// Models where omitting `thinking` still leaves adaptive thinking enabled
/// (Claude thinking docs, per-model table: the 5.x Fable / Mythos / Opus /
/// Sonnet generations and Mythos Preview; Opus 4.x and Sonnet 4.x are off).
fn adaptive_thinking_is_default(model: &str) -> bool {
    let normalized = normalize_model_name(model);
    [
        "fable-5",
        "mythos-5",
        "mythos-preview",
        "opus-5",
        "sonnet-5",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

fn normalize_model_name(model: &str) -> String {
    model.trim().to_ascii_lowercase().replace(['.', '_'], "-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_explicit_reasoning_effort_across_request_formats() {
        for (body, expected) in [
            (json!({"reasoning": {"effort": "xhigh"}}), "xhigh"),
            (json!({"reasoning_effort": "none"}), "none"),
            (
                json!({"thinking": {"type": "adaptive"}, "output_config": {"effort": "max"}}),
                "max",
            ),
            (
                json!({"generationConfig": {"thinkingConfig": {"thinkingLevel": "HIGH"}}}),
                "high",
            ),
            (
                json!({"generation_config": {"thinking_config": {"thinking_level": "low"}}}),
                "low",
            ),
            (
                json!({"reasoning": {"effort": " "}, "reasoning_effort": " high "}),
                "high",
            ),
        ] {
            assert_eq!(reasoning_effort(&body).as_deref(), Some(expected));
        }
    }

    #[test]
    fn respects_claude_thinking_state_before_reading_effort() {
        for (body, expected) in [
            (
                json!({"thinking": {"type": "disabled"}, "output_config": {"effort": "high"}}),
                Some("none"),
            ),
            (json!({"output_config": {"effort": "medium"}}), Some("none")),
            (
                json!({"model": "claude-opus-4-6", "output_config": {"effort": "high"}}),
                Some("none"),
            ),
            (
                json!({"model": "claude-sonnet-5", "output_config": {"effort": "high"}}),
                Some("high"),
            ),
            (
                json!({"model": "claude-sonnet-5", "thinking": {"type": "disabled"}, "output_config": {"effort": "high"}}),
                Some("none"),
            ),
            (
                json!({"thinking": {"type": "enabled", "budget_tokens": 8192}, "output_config": {"effort": "medium"}}),
                Some("medium"),
            ),
            (
                json!({"thinking": {"type": "adaptive"}, "output_config": {"effort": "max"}}),
                Some("max"),
            ),
            (json!({"thinking": {"type": "disabled"}}), Some("none")),
            (json!({"model": "claude-sonnet-5"}), None),
        ] {
            assert_eq!(reasoning_effort(&body).as_deref(), expected, "{body}");
        }
    }

    #[test]
    fn does_not_infer_reasoning_effort_from_model_or_token_budget() {
        for body in [
            json!({"model": "gpt-5"}),
            json!({"thinking": {"type": "enabled", "budget_tokens": 8192}}),
            json!({"reasoning": {"effort": null}}),
            json!({"reasoning_effort": 123}),
        ] {
            assert_eq!(reasoning_effort(&body), None);
        }
    }

    #[test]
    fn current_generation_models_think_by_default() {
        for model in [
            "claude-sonnet-5",
            "claude-sonnet-5-5",
            "claude-opus-5",
            "claude-opus-5-5",
            "claude-fable-5-1",
            "claude-mythos-5-1",
        ] {
            assert!(adaptive_thinking_is_default(model), "model={model}");
        }
        for model in ["claude-opus-4-8", "claude-opus-4-5", "claude-sonnet-4-6"] {
            assert!(!adaptive_thinking_is_default(model), "model={model}");
        }
    }
}
