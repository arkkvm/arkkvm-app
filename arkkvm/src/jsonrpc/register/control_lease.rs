#![allow(unused_imports)]
use crate::jsonrpc::registry::RpcRegistry;

pub(crate) fn register(registry: &mut RpcRegistry) {
    // Control lease (View vs Control arbitration)
    registry.register_async_with_session("getControlState", |_params, _session_id| {
        Box::pin(async move {
            let state = crate::control_lease::get_control_state().await;
            Ok(serde_json::to_value(state)?)
        })
    });
    registry.register_async_with_session("requestControl", |_params, session_id| {
        Box::pin(async move { crate::control_lease::request_control(&session_id).await })
    });
    registry.register_async_with_session("grantControl", |params, session_id| {
        Box::pin(async move {
            let request_id = params
                .as_ref()
                .and_then(|v| v.get("requestId"))
                .and_then(|v| v.as_str());
            crate::control_lease::grant_control(&session_id, request_id).await
        })
    });
    registry.register_async_with_session("denyControl", |params, session_id| {
        Box::pin(async move {
            let request_id = params
                .as_ref()
                .and_then(|v| v.get("requestId"))
                .and_then(|v| v.as_str());
            crate::control_lease::deny_control(&session_id, request_id).await
        })
    });
    registry.register_async_with_session("takeOverControl", |_params, session_id| {
        Box::pin(async move { crate::control_lease::take_over_control(&session_id).await })
    });
    registry.register_async_with_session("releaseControl", |_params, session_id| {
        Box::pin(async move { crate::control_lease::release_control(&session_id).await })
    });

}
