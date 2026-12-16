//! Organization policies that change how QuickVault behaves.

use std::time::Duration;

use serde_json::Value;

use crate::api::sync::PolicyRaw;

/// `PolicyType.MaximumVaultTimeout = 9` in bitwarden/server at
/// 1115778cd68190375a909d700483ba70c0d7e9bd, `src/Core/AdminConsole/Enums/PolicyType.cs`.
pub const POLICY_MAXIMUM_VAULT_TIMEOUT: u8 = 9;

/// The longest lock timeout the enabled "MaximumVaultTimeout" policies allow, or `None`
/// when no such policy applies. With more than one, the smallest wins.
///
/// The policy `data` is `{"minutes": <n>, "action": "lock" | "logOut" | null}`. The server
/// has no typed model for it (it stores the client's JSON); the shape is the one in
/// bitwarden/server at 1115778cd68190375a909d700483ba70c0d7e9bd,
/// `util/Seeder/Seeds/fixtures/presets/features/policy-enterprise.json`
/// (`"maximumVaultTimeout": { "minutes": 30, "action": "lock" }`). `action` does not
/// change the limit, so it is not read here. A policy without a positive whole number of
/// minutes is ignored, as the Bitwarden clients do (they test `if (policy.minutes)`).
/// Some servers send `data` as a JSON string; that form is parsed too.
pub fn max_vault_timeout(policies: &[PolicyRaw]) -> Option<Duration> {
    policies
        .iter()
        .filter(|p| p.enabled && p.r#type == POLICY_MAXIMUM_VAULT_TIMEOUT)
        .filter_map(|p| p.data.as_ref().and_then(minutes))
        .min()
        .map(|m| Duration::from_secs(m.saturating_mul(60)))
}

/// The positive whole `minutes` of a policy `data` object (or of a JSON string holding one).
fn minutes(data: &Value) -> Option<u64> {
    let parsed;
    let obj = match data {
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s).ok()?;
            parsed.as_object()?
        }
        v => v.as_object()?,
    };
    ["minutes", "Minutes"]
        .iter()
        .find_map(|k| obj.get(*k))
        .and_then(Value::as_u64)
        .filter(|m| *m > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn policy(ty: u8, enabled: bool, data: Value) -> PolicyRaw {
        serde_json::from_value(json!({
            "id": uuid::Uuid::new_v4(),
            "organizationId": uuid::Uuid::new_v4(),
            "type": ty,
            "enabled": enabled,
            "data": data,
        }))
        .unwrap()
    }

    #[test]
    fn max_vault_timeout_policy_parsed() {
        let p = [policy(9, true, json!({ "minutes": 30, "action": "lock" }))];
        assert_eq!(max_vault_timeout(&p), Some(Duration::from_secs(30 * 60)));
        // `action` may be missing or null.
        let p = [policy(9, true, json!({ "minutes": 5, "action": null }))];
        assert_eq!(max_vault_timeout(&p), Some(Duration::from_secs(300)));
        // PascalCase keys and a JSON-string `data`.
        let p = [policy(9, true, json!("{\"Minutes\":7}"))];
        assert_eq!(max_vault_timeout(&p), Some(Duration::from_secs(420)));
        // Other policy types never count.
        let p = [policy(1, true, json!({ "minutes": 1 }))];
        assert_eq!(max_vault_timeout(&p), None);
        assert_eq!(max_vault_timeout(&[]), None);
    }

    #[test]
    fn disabled_policy_ignored() {
        let p = [policy(9, false, json!({ "minutes": 1 }))];
        assert_eq!(max_vault_timeout(&p), None);
        // Unusable data is ignored too: missing, zero, negative, not a whole number.
        for data in [
            Value::Null,
            json!({}),
            json!({ "minutes": 0 }),
            json!({ "minutes": -5 }),
            json!({ "minutes": "30" }),
            json!({ "minutes": 1.5 }),
            json!("not json"),
        ] {
            let p = [policy(9, true, data.clone())];
            assert_eq!(max_vault_timeout(&p), None, "{data}");
        }
    }

    #[test]
    fn smallest_of_multiple_policies_wins() {
        let p = [
            policy(9, true, json!({ "minutes": 60 })),
            policy(9, false, json!({ "minutes": 1 })),
            policy(9, true, json!({ "minutes": 15, "action": "logOut" })),
            policy(9, true, json!({ "minutes": 0 })),
            policy(9, true, json!({ "minutes": 480 })),
        ];
        assert_eq!(max_vault_timeout(&p), Some(Duration::from_secs(15 * 60)));
    }
}
