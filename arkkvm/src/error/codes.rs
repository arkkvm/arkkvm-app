//! Stable business error codes.
//!
//! `data.code` (string) and `data.value` (negative int) are generated from the
//! same table so they cannot drift. Only codes that are actually emitted should
//! be treated as frozen API; unused entries may still change before first use.

macro_rules! error_codes {
    ($( $variant:ident => ($key:literal, $value:literal, $msg:literal, $control:literal) ),* $(,)?) => {
        #[allow(dead_code)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ErrorCode {
            $( $variant ),*
        }

        impl ErrorCode {
            pub const fn as_str(self) -> &'static str {
                match self { $( Self::$variant => $key ),* }
            }

            pub const fn value(self) -> i32 {
                match self { $( Self::$variant => $value ),* }
            }

            pub const fn default_message(self) -> &'static str {
                match self { $( Self::$variant => $msg ),* }
            }

            /// Control errors keep the legacy top-level `-32001` and object `data`.
            pub const fn is_control(self) -> bool {
                match self { $( Self::$variant => $control ),* }
            }

            pub const ALL: &'static [ErrorCode] = &[ $( Self::$variant ),* ];
        }
    };
}

error_codes! {
    // Control (-110xx)
    ControlDenied              => ("controlDenied", -11001, "control denied", true),
    ControlBusy                => ("controlBusy", -11002, "control arbitration busy", true),
    ControlStale               => ("controlStale", -11003, "control request is stale", true),
    McpDisabled                => ("mcpDisabled", -11004, "MCP is disabled", true),
    ControlSessionNotFound     => ("controlSessionNotFound", -11005, "session not found", false),
    ControlNotSlotHolder       => ("controlNotSlotHolder", -11006, "session is not the role slot holder", false),
    ControlTakeOverUserOnly    => ("controlTakeOverUserOnly", -11007, "only user can takeOverControl", false),
    ForbiddenForAgent          => ("forbiddenForAgent", -11008, "RPC method forbidden for agent", true),

    // VirtualMedia (-120xx)
    VmAlreadyMounted           => ("vmAlreadyMounted", -12001, "another virtual media is already mounted", false),
    VmUrlUnreachable           => ("vmUrlUnreachable", -12002, "virtual media URL is unreachable", false),
    VmUrlNoRange               => ("vmUrlNoRange", -12003, "virtual media URL does not support byte ranges", false),
    VmUrlInvalidScheme         => ("vmUrlInvalidScheme", -12004, "unsupported url scheme", false),
    VmUrlRangeMismatch         => ("vmUrlRangeMismatch", -12005, "virtual media URL returned an unexpected byte range", false),
    VmImageNotFound            => ("vmImageNotFound", -12006, "image file not found", false),
    VmBuiltinNotFound          => ("vmBuiltinNotFound", -12007, "image not found in built-in resources", false),
    VmInvalidMode              => ("vmInvalidMode", -12008, "invalid virtual media mode", false),
    VmNbdUnavailable           => ("vmNbdUnavailable", -12009, "nbd device not available", false),
    VmNbdReadyTimeout          => ("vmNbdReadyTimeout", -12010, "nbd ready timeout", false),
    VmWebRtcInactive           => ("vmWebRtcInactive", -12011, "not active session", false),

    // Storage / Upload (-130xx)
    StorageInvalidFilename     => ("storageInvalidFilename", -13001, "invalid filename", false),
    StorageFileExists          => ("storageFileExists", -13002, "file already exists", false),
    StorageUploadInProgress    => ("storageUploadInProgress", -13003, "upload already in progress", false),
    StorageUploadNotFound      => ("storageUploadNotFound", -13004, "upload not found", false),
    StorageUploadHandleClosed  => ("storageUploadHandleClosed", -13005, "upload file handle not open", false),
    StorageUploadWriteIncomplete => ("storageUploadWriteIncomplete", -13006, "failed to write all data", false),
    StorageUsbSidecarUnavailable => ("storageUsbSidecarUnavailable", -13008, "USB sidecar not available", false),

    // FileTransfer (-131xx)
    FtPathEmpty                => ("ftPathEmpty", -13101, "empty path or name", false),
    FtPathUnsafe               => ("ftPathUnsafe", -13102, "unsafe path", false),
    FtPathOutsideRoot          => ("ftPathOutsideRoot", -13103, "path outside allowed directory", false),
    FtNotRegularFile           => ("ftNotRegularFile", -13104, "not a regular file", false),
    FtVolumeNotMounted         => ("ftVolumeNotMounted", -13105, "file transfer filesystem is not mounted", false),
    FtMountFailed              => ("ftMountFailed", -13106, "failed to mount file system", false),
    FtUnmountFailed            => ("ftUnmountFailed", -13107, "failed to unmount file transfer", false),
    FtFileNotFound             => ("ftFileNotFound", -13109, "file not found", false),
    FtOffsetBeyondEof          => ("ftOffsetBeyondEof", -13110, "offset beyond file size", false),

    // USB (-140xx)
    UsbServiceNotInit          => ("usbServiceNotInit", -14001, "USB service not initialized", false),
    UsbNetworkAdapterLocked    => ("usbNetworkAdapterLocked", -14005, "USB virtual NIC is controlled by SSH Forwarding", false),
    UsbMcpDisabledForSsh       => ("usbMcpDisabledForSsh", -14006, "enable MCP before SSH Forwarding", false),
    UsbSshFwdBlocksMic         => ("usbSshFwdBlocksMic", -14007, "microphone emulation is unavailable while SSH Forwarding is on", false),
    UsbMicDeviceDisabled       => ("usbMicDeviceDisabled", -14008, "microphone device is not enabled", false),
    UsbMicPersistFailed        => ("usbMicPersistFailed", -14009, "failed to save microphone emulation", false),

    // Cloud (-151xx)
    CloudUrlEmpty              => ("cloudUrlEmpty", -15101, "API/app URL empty", false),
    CloudUrlSchemeUnsupported  => ("cloudUrlSchemeUnsupported", -15102, "unsupported url scheme", false),
    CloudUrlNotOrigin          => ("cloudUrlNotOrigin", -15103, "the url is not valid", false),
    CloudStateInvalid          => ("cloudStateInvalid", -15104, "invalid cloud state", false),
    CloudNotConfigured         => ("cloudNotConfigured", -15105, "cloud is not configured", false),
    CloudDeregisterFailed      => ("cloudDeregisterFailed", -15106, "cloud deregister failed", false),
    CloudBindingRequestMissing => ("cloudBindingRequestMissing", -15107, "binding request is missing", false),
    CloudBindingRequestMismatch => ("cloudBindingRequestMismatch", -15108, "binding request does not match", false),
    CloudBindingRequestExpired => ("cloudBindingRequestExpired", -15109, "binding request has expired", false),
    CloudBindingCloudChanged   => ("cloudBindingCloudChanged", -15110, "cloud configuration has changed", false),
    CloudBindingRequestFailed  => ("cloudBindingRequestFailed", -15111, "failed to create binding request", false),
    CloudBindingRegisterFailed => ("cloudBindingRegisterFailed", -15112, "failed to register device with cloud", false),
    CloudBindingInvalidRequest => ("cloudBindingInvalidRequest", -15113, "invalid binding request", false),

    // OTA (-152xx)
    OtaUpdateInProgress        => ("otaUpdateInProgress", -15201, "update already in progress", false),
    OtaAutoUpdateDisabled      => ("otaAutoUpdateDisabled", -15202, "auto update is disabled", false),
    OtaSignatureInvalid        => ("otaSignatureInvalid", -15203, "signature verification failed", false),
    OtaDownloadFailed          => ("otaDownloadFailed", -15204, "download failed", false),

    // Audio (-160xx)
    AudioPlaybackSetFailed     => ("audioPlaybackSetFailed", -16002, "failed to set audio playback", false),
    AudioPlaybackDisabled      => ("audioPlaybackDisabled", -16003, "audio playback is disabled", false),

    // Video (-161xx)
    VideoQualityOutOfRange     => ("videoQualityOutOfRange", -16101, "quality must be between 0.0 and 1.0", false),

    // Config / Macros / Serial / Reboot / TLS / Jiggler (-170xx)
    CfgMacrosMissing           => ("cfgMacrosMissing", -17001, "missing or invalid macros", false),
    CfgMacrosTooMany           => ("cfgMacrosTooMany", -17002, "too many macros", false),
    CfgMacroInvalid            => ("cfgMacroInvalid", -17003, "invalid macro", false),
    CfgKeyboardLayoutUnsupported => ("cfgKeyboardLayoutUnsupported", -17004, "unsupported keyboard layout", false),
    TlsModeInvalid             => ("tlsModeInvalid", -17006, "invalid TLS mode", false),
    TlsPemInvalid              => ("tlsPemInvalid", -17007, "invalid certificate or private key", false),
    SerialBaudInvalid          => ("serialBaudInvalid", -17008, "invalid baud rate", false),
    SerialDataBitsInvalid      => ("serialDataBitsInvalid", -17009, "invalid data bits", false),
    SerialStopBitsInvalid      => ("serialStopBitsInvalid", -17010, "invalid stop bits", false),
    SerialParityInvalid        => ("serialParityInvalid", -17011, "invalid parity", false),
    CfgRebootFailed            => ("cfgRebootFailed", -17012, "failed to execute reboot command", false),
    JigglerNotInit             => ("jigglerNotInit", -17013, "jiggler not initialized", false),
    JigglerInactivityTooLow    => ("jigglerInactivityTooLow", -17014, "inactivity limit must be at least 30 seconds", false),
    DevChannelSetFailed        => ("devChannelSetFailed", -17017, "failed to set dev channel state", false),

    // Session (-180xx)
    SessionNotFound            => ("sessionNotFound", -18001, "session not found", false),

    // Tailscale (-181xx)
    TailscaleStateFailed       => ("tailscaleStateFailed", -18104, "failed to get tailscale state", false),

    // Network / VLAN / WOL / SSHD (-150xx)
    NetStaticIpv4Incomplete    => ("netStaticIpv4Incomplete", -15001, "static IPv4 configuration incomplete", false),
    NetInvalidIpv4             => ("netInvalidIpv4", -15002, "invalid IPv4 address", false),
    NetInvalidSubnet           => ("netInvalidSubnet", -15003, "invalid subnet mask", false),
    NetInvalidGateway          => ("netInvalidGateway", -15004, "invalid gateway", false),
    NetInvalidDns              => ("netInvalidDns", -15005, "invalid DNS server", false),
    NetInvalidIpv6             => ("netInvalidIpv6", -15006, "invalid IPv6 address", false),
    NetInvalidProxyUrl         => ("netInvalidProxyUrl", -15007, "invalid proxy URL", false),
    VlanRoleInvalid            => ("vlanRoleInvalid", -15008, "invalid VLAN role", false),
    VlanApplyFailed            => ("vlanApplyFailed", -15009, "failed to apply VLAN settings", false),
    VlanSaveFailed             => ("vlanSaveFailed", -15010, "failed to save VLAN settings", false),
    VlanNotEnabled             => ("vlanNotEnabled", -15011, "VLAN mode is not enabled", false),
    VlanIdOutOfRange           => ("vlanIdOutOfRange", -15012, "VLAN ID out of range", false),
    VlanIdsMustDiffer          => ("vlanIdsMustDiffer", -15013, "primary and secondary VLAN IDs must differ", false),
    VlanPrimaryMissing         => ("vlanPrimaryMissing", -15014, "primary VLAN is not configured", false),
    VlanStaticInvalid          => ("vlanStaticInvalid", -15015, "invalid VLAN static IP settings", false),
    VlanRedirectUnavailable    => ("vlanRedirectUnavailable", -15016, "VLAN redirect info unavailable", false),
    WolInvalidMac              => ("wolInvalidMac", -15018, "invalid MAC address", false),
    WolBroadcastFailed         => ("wolBroadcastFailed", -15019, "enable broadcast failed", false),
    SshdScriptMissing          => ("sshdScriptMissing", -15020, "SSHD init script not found", false),
    SshdStartStopFailed        => ("sshdStartStopFailed", -15021, "SSHD start/stop/restart failed", false),
    SshKeyRemoveFailed         => ("sshKeyRemoveFailed", -15022, "failed to remove SSH key file", false),

    // RPC fallback (-190xx)
    RpcInternal                => ("rpcInternal", -19001, "internal error", false),
}

#[cfg(test)]
mod tests {
    use super::ErrorCode;
    use std::collections::HashSet;

    #[test]
    fn codes_and_values_are_unique() {
        let mut codes = HashSet::new();
        let mut values = HashSet::new();
        for code in ErrorCode::ALL {
            assert!(codes.insert(code.as_str()), "duplicate data.code: {}", code.as_str());
            assert!(values.insert(code.value()), "duplicate data.value: {}", code.value());
            assert!(code.value() < 0, "data.value must be negative: {}", code.value());
        }
    }

    #[test]
    fn only_legacy_application_errors_use_top_level_32001() {
        // Application-style errors use -32001 + {code,message,value}.
        assert!(ErrorCode::ControlDenied.is_control());
        assert!(ErrorCode::ControlBusy.is_control());
        assert!(ErrorCode::ControlStale.is_control());
        assert!(ErrorCode::McpDisabled.is_control());
        assert!(ErrorCode::ForbiddenForAgent.is_control());

        // Other control-adjacent codes keep the -32603 top-level behavior.
        assert!(!ErrorCode::ControlSessionNotFound.is_control());
        assert!(!ErrorCode::ControlNotSlotHolder.is_control());
        assert!(!ErrorCode::ControlTakeOverUserOnly.is_control());
        assert!(!ErrorCode::VmAlreadyMounted.is_control());
    }
}
