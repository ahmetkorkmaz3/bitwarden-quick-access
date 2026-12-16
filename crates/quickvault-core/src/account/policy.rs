//! Organization policies that change how QuickVault behaves.

use std::time::Duration;

use serde_json::{Map, Value};

use crate::api::sync::PolicyRaw;

/// `PolicyType.MaximumVaultTimeout = 9` in bitwarden/server at
/// 1115778cd68190375a909d700483ba70c0d7e9bd, `src/Core/AdminConsole/Enums/PolicyType.cs`.
pub const POLICY_MAXIMUM_VAULT_TIMEOUT: u8 = 9;

/// What happens when the lock timeout of an account runs out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutAction {
    /// Drop the keys. The next unlock works offline.
    Lock,
    /// Lock, and forget the session: the refresh token is cleared on disk. The vault cache
    /// stays, so the next unlock still works offline, but the next sync is
    /// `SessionExpired` and needs a new login.
    LogOut,
}

/// The policy `data` value for `TimeoutAction::LogOut`. The values are the ones of
/// bitwarden/clients at 4b1ce5c5fe310dcdee74f184969cd0a3afd9cf82,
/// `libs/common/src/key-management/session-timeout/types/session-timeout.type.ts`
/// (`SessionTimeoutAction = null | "lock" | "logOut"`) and
/// `libs/common/src/key-management/vault-timeout/enums/vault-timeout-action.enum.ts`
/// (`Lock: "lock"`, `LogOut: "logOut"`).
const ACTION_LOG_OUT: &str = "logOut";

/// The enabled "MaximumVaultTimeout" policies, as their `data` objects.
///
/// The policy `data` is `{"minutes": <n>, "action": "lock" | "logOut" | null}` (and an
/// optional `type`, not used here). The server has no typed model for it (it stores the
/// client's JSON); the shape is the one in bitwarden/server at
/// 1115778cd68190375a909d700483ba70c0d7e9bd (checked again at
/// 9ae415235022a73e52acc72ad4453c421606ab82),
/// `util/Seeder/Seeds/fixtures/presets/features/policy-enterprise.json`
/// (`"maximumVaultTimeout": { "minutes": 30, "action": "lock" }`), and the client type
/// `MaximumSessionTimeoutPolicyData { type?, minutes: number, action? }` of
/// bitwarden/clients at 4b1ce5c5fe310dcdee74f184969cd0a3afd9cf82,
/// `libs/common/src/key-management/session-timeout/types/maximum-session-timeout-policy.type.ts`.
/// Some servers send `data` as a JSON string, or with PascalCase keys; both are read.
fn timeout_policies(policies: &[PolicyRaw]) -> impl Iterator<Item = Map<String, Value>> + '_ {
    policies
        .iter()
        .filter(|p| p.enabled && p.r#type == POLICY_MAXIMUM_VAULT_TIMEOUT)
        .filter_map(|p| p.data.as_ref().and_then(object))
}

/// The longest lock timeout the enabled "MaximumVaultTimeout" policies allow, or `None`
/// when no such policy applies. With more than one, the smallest wins. A policy without a
/// positive whole number of minutes is ignored, as the Bitwarden clients do (they test
/// `if (policy.minutes)`).
pub fn max_vault_timeout(policies: &[PolicyRaw]) -> Option<Duration> {
    timeout_policies(policies)
        .filter_map(|o| minutes(&o))
        .min()
        .map(|m| Duration::from_secs(m.saturating_mul(60)))
}

/// The action the enabled "MaximumVaultTimeout" policies ask for when the timeout runs
/// out, or `None` when no such policy applies. `"logOut"` is `LogOut`; anything else
/// (`"lock"`, missing, null, unknown) is `Lock`. With more than one policy, `LogOut` wins:
/// policies apply to all members, the stricter one counts (fail-safe). The Bitwarden
/// clients read the same field (`maxSessionTimeoutPolicyData.action`, in
/// `libs/common/src/key-management/vault-timeout/services/vault-timeout-settings.service.ts`
/// at the commit above).
pub fn timeout_action(policies: &[PolicyRaw]) -> Option<TimeoutAction> {
    timeout_policies(policies)
        .map(
            |o| match field(&o, "action", "Action").and_then(Value::as_str) {
                Some(ACTION_LOG_OUT) => TimeoutAction::LogOut,
                _ => TimeoutAction::Lock,
            },
        )
        .max_by_key(|a| *a == TimeoutAction::LogOut)
}

/// A policy `data` object (or a JSON string holding one).
fn object(data: &Value) -> Option<Map<String, Value>> {
    match data {
        Value::String(s) => match serde_json::from_str::<Value>(s).ok()? {
            Value::Object(o) => Some(o),
            _ => None,
        },
        Value::Object(o) => Some(o.clone()),
        _ => None,
    }
}

fn field<'a>(obj: &'a Map<String, Value>, camel: &str, pascal: &str) -> Option<&'a Value> {
    obj.get(camel).or_else(|| obj.get(pascal))
}

/// The positive whole `minutes` of a policy `data` object.
fn minutes(obj: &Map<String, Value>) -> Option<u64> {
    field(obj, "minutes", "Minutes")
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
    fn timeout_action_logout_is_read() {
        let a = |p: &[PolicyRaw]| timeout_action(p);
        // No policy: no action from a policy.
        assert_eq!(a(&[]), None);
        assert_eq!(a(&[policy(1, true, json!({ "action": "logOut" }))]), None);
        assert_eq!(a(&[policy(9, false, json!({ "action": "logOut" }))]), None);
        // "lock", a missing or null action, and unknown values all lock.
        for data in [
            json!({ "minutes": 30, "action": "lock" }),
            json!({ "minutes": 30 }),
            json!({ "minutes": 30, "action": null }),
            json!({ "minutes": 30, "action": "explode" }),
            json!({ "minutes": 30, "action": 1 }),
        ] {
            assert_eq!(
                a(&[policy(9, true, data.clone())]),
                Some(TimeoutAction::Lock),
                "{data}"
            );
        }
        assert_eq!(
            a(&[policy(
                9,
                true,
                json!({ "minutes": 30, "action": "logOut" })
            )]),
            Some(TimeoutAction::LogOut)
        );
        // PascalCase key and a JSON-string `data`.
        assert_eq!(
            a(&[policy(
                9,
                true,
                json!("{\"Minutes\":5,\"Action\":\"logOut\"}")
            )]),
            Some(TimeoutAction::LogOut)
        );
        // With more than one policy, log out wins (the stricter action).
        let p = [
            policy(9, true, json!({ "minutes": 60, "action": "lock" })),
            policy(9, true, json!({ "minutes": 15, "action": "logOut" })),
        ];
        assert_eq!(a(&p), Some(TimeoutAction::LogOut));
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
