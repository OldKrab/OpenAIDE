use crate::agent::acp_schema::{SessionConfigOption, SetSessionConfigOptionResponse};

use super::normalize_config_options;

#[test]
fn normalizes_mixed_select_and_boolean_options_in_agent_order() {
    let catalog = normalize_config_options(
        "codex",
        vec![
            SessionConfigOption::boolean("brave_mode", "Brave Mode", true)
                .description("Skip confirmation prompts"),
            SessionConfigOption::select(
                "model",
                "Model",
                "gpt-5",
                vec![crate::agent::acp_schema::SessionConfigSelectOption::new(
                    "gpt-5", "GPT-5",
                )],
            ),
        ],
    );

    assert_eq!(catalog.options.len(), 2);
    assert_eq!(catalog.options[0].id, "brave_mode");
    assert_eq!(catalog.options[1].id, "model");
    assert_eq!(
        serde_json::to_value(&catalog.options[0]).unwrap(),
        serde_json::json!({
            "id": "brave_mode",
            "label": "Brave Mode",
            "description": "Skip confirmation prompts",
            "kind": "boolean",
            "current_value": { "type": "boolean", "value": true },
            "values": [],
        }),
    );
}

#[test]
fn malformed_or_unknown_option_kinds_are_ignored_without_losing_valid_options() {
    let response: SetSessionConfigOptionResponse = serde_json::from_value(serde_json::json!({
        "configOptions": [
            {
                "id": "future",
                "name": "Future control",
                "type": "slider",
                "currentValue": 3
            },
            {
                "id": "brave_mode",
                "name": "Brave Mode",
                "type": "boolean",
                "currentValue": false
            }
        ]
    }))
    .unwrap();

    let catalog = normalize_config_options("codex", response.config_options);

    assert_eq!(catalog.options.len(), 1);
    assert_eq!(catalog.options[0].id, "brave_mode");
    assert_eq!(catalog.options[0].current_value.as_bool(), Some(false));
}

#[test]
fn model_values_keep_their_listed_input_modalities_and_drop_other_meta() {
    let response: SetSessionConfigOptionResponse = serde_json::from_value(serde_json::json!({
        "configOptions": [{
            "id": "model",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": "hears",
            "options": [
                {
                    "value": "hears",
                    "name": "Hears",
                    "_meta": {
                        "openaide": { "inputModalities": ["text", "image", "audio"] },
                        "vendor": { "secret": "dropped" }
                    }
                },
                {
                    "value": "reads",
                    "name": "Reads",
                    "_meta": { "openaide": { "inputModalities": ["text"] } }
                },
                { "value": "unlisted", "name": "Unlisted" },
                {
                    "value": "malformed",
                    "name": "Malformed",
                    "_meta": { "openaide": { "inputModalities": ["text", 3] } }
                }
            ]
        }]
    }))
    .unwrap();

    let catalog = normalize_config_options("codex", response.config_options);

    let modalities = catalog.options[0]
        .values
        .iter()
        .map(|value| value.input_modalities.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        modalities,
        [
            Some(vec![
                "text".to_string(),
                "image".to_string(),
                "audio".to_string()
            ]),
            Some(vec!["text".to_string()]),
            None,
            None,
        ]
    );
    // The stored catalog round-trips the list and no other `_meta`.
    let stored = serde_json::to_value(&catalog).unwrap();
    assert!(!stored.to_string().contains("secret"));
    assert_eq!(
        serde_json::from_value::<crate::protocol::model::ConfigOptionsCatalog>(stored).unwrap(),
        catalog
    );
    // A catalog stored before the field existed still loads.
    let legacy: crate::protocol::model::ConfigOptionValue =
        serde_json::from_value(serde_json::json!({ "id": "gpt-5", "label": "GPT-5" })).unwrap();
    assert_eq!(legacy.input_modalities, None);
}
