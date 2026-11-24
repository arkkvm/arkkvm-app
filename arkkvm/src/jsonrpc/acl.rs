//! Agent session denylist and RPC error logging helpers.

use tracing::{debug, error, warn};

use crate::jsonrpc::protocol::JsonRpcError;
use crate::session::SessionRole;
use crate::web::get_global_app_state;

/// Access / Network / Advanced Settings **write** RPCs forbidden for Agent sessions.
/// Read (`get*`) counterparts stay allowed. Keep in sync with `docs/AGENT_RPC_ACL.md`.
pub const AGENT_FORBIDDEN_METHODS: &[&str] = &[
    // Access
    "setCloudState",
    "setCloudUrl",
    "deregisterDevice",
    "setTLSState",
    "switchTailscale",
    "registerTailscale",
    "registerTailscaleForce",
    // Network
    "setNetworkSettings",
    "renewDHCPLease",
    "setVlanSettings",
    "renewVlanDhcpLease",
    "resetNetworkFactory",
    // Advanced (settings + diagnostic mutations)
    "setDevModeState",
    "setSSHKeyState",
    "setLocalLoopbackOnly",
    "facrotyReset",
    "resetConfig",
    "collectEvidence",
    "startLocalFileDownload",
    "deleteCollectedEvidence",
    "setMcpEnabled",
    "setSshForwarding",
];

pub fn agent_forbidden_method(method: &str) -> bool {
    AGENT_FORBIDDEN_METHODS.contains(&method)
}

pub(crate) fn is_hid_method(method: &str) -> bool {
    matches!(
        method,
        "keyboardReport" | "absMouseReport" | "relMouseReport" | "wheelReport"
    )
}

fn truncate_log_field(value: &str) -> String {
    const MAX: usize = 512;
    if value.chars().count() <= MAX {
        return value.to_string();
    }
    let mut out: String = value.chars().take(MAX).collect();
    out.push('…');
    out
}

/// Log one RPC error response with the business fields. HID reports are
/// high-frequency and log at debug; true internal failures log at error;
/// expected business failures log at warn.
pub(crate) fn log_rpc_error(method: &str, session_id: &str, err: &JsonRpcError) {
    let (app_code, app_value, app_message) = err
        .data
        .as_ref()
        .and_then(|data| data.as_object())
        .map(|map| {
            (
                map.get("code").and_then(|v| v.as_str()).unwrap_or("rpcInternal").to_string(),
                map.get("value").and_then(|v| v.as_i64()).unwrap_or(-19001),
                map.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            )
        })
        .unwrap_or_else(|| ("rpcInternal".to_string(), -19001, String::new()));

    let app_message = truncate_log_field(&app_message);
    if is_hid_method(method) {
        debug!(
            method = %method,
            rpc_code = err.code,
            app_code = %app_code,
            app_value,
            session = %session_id,
            "RPC error response"
        );
    } else if app_code == "rpcInternal" {
        error!(
            method = %method,
            rpc_code = err.code,
            app_code = %app_code,
            app_value,
            app_message = %app_message,
            session = %session_id,
            "RPC error response"
        );
    } else {
        warn!(
            method = %method,
            rpc_code = err.code,
            app_code = %app_code,
            app_value,
            app_message = %app_message,
            session = %session_id,
            "RPC error response"
        );
    }
}

/// Fail-closed for denylist methods: unknown session is treated as restricted.
pub(crate) async fn session_restricted_as_agent(session_id: &str) -> bool {
    match get_global_app_state().get_session_by_id(session_id).await {
        Some(session) => session.role == SessionRole::Agent,
        None => true,
    }
}

#[cfg(test)]
mod agent_acl_tests {
    use super::{AGENT_FORBIDDEN_METHODS, agent_forbidden_method};
    use crate::jsonrpc::create_default_registry;

    #[test]
    fn denylist_matches_plan_writes() {
        assert!(agent_forbidden_method("setTLSState"));
        assert!(agent_forbidden_method("setNetworkSettings"));
        assert!(agent_forbidden_method("setMcpEnabled"));
        assert!(agent_forbidden_method("facrotyReset"));
        assert!(agent_forbidden_method("collectEvidence"));
        assert!(!agent_forbidden_method("getTLSState"));
        assert!(!agent_forbidden_method("getNetworkSettings"));
        assert!(!agent_forbidden_method("getMcpEnabled"));
        assert!(!agent_forbidden_method("getSshForwarding"));
        assert!(!agent_forbidden_method("ping"));
        assert!(!agent_forbidden_method("getDeviceID"));
    }

    #[test]
    fn denylist_methods_are_registered() {
        let registry = create_default_registry();
        let registered: std::collections::HashSet<_> =
            registry.list_methods().into_iter().map(|s| s.as_str()).collect();
        for method in AGENT_FORBIDDEN_METHODS {
            assert!(
                registered.contains(method),
                "AGENT_FORBIDDEN_METHODS entry `{method}` is not registered"
            );
        }
    }
}
