# USB 错误参考（sidecar → WebRTC）

本文档整理 USB 相关错误从 `usb_devices` sidecar 到浏览器/客户端的完整链路：sidecar 内部 `UsbError`、Zenoh 响应，以及经 WebRTC JSON-RPC 返回给前端的格式与内容。

- 错误枚举定义：[`src/error.rs`](../src/error.rs)
- Protobuf 响应字段：[`proto/usb_devices.proto`](../../../proto/usb_devices.proto)
- Zenoh 序列化与分类：[`src/control/zenoh.rs`](../src/control/zenoh.rs)

内部使用 `Result<T, UsbError>`；通过 Zenoh 返回上层时，`UsbError` 经 `to_string()` 写入响应的 `error` 字段（`apply_runtime_config` 额外携带 `error_code` 与 `retryable`）。

---

## 1. `UsbError` 枚举

| 变体 | 上层看到的格式 | 含义 |
|------|---------------|------|
| `InvalidArgument` | `Invalid argument: {msg}` | 参数、协议、通道、解析错误 |
| `UDCError` | `UDC operation failed: {msg}` | UDC 初始化、状态恢复超时 |
| `GadgetError` | `Gadget operation failed: {msg}` | configfs、gadget bind/unbind、UAC 子进程 |
| `ChangeRejected` | `Change rejected by upper layer: {msg}` | 变更被 ChangeHandler 或业务规则拒绝 |
| `DeviceNotEnabled` | `Device not enabled: {msg}` | UMS 功能开关关闭 |
| `DeviceNotFound` | `File not found: {msg}` | sysfs/configfs 路径或 LUN/HID 节点不存在 |
| `FileNotFound` | `File not found: {msg}` | 镜像文件路径不存在 |
| `StrictModeViolation` | `Strict mode violation: {msg}` | 已定义，**当前代码未使用** |
| `IoError` | `IO Error: {msg}` | 读目录/sysfs、写 LUN file 等 IO 失败 |
| `EndpointBudgetExceeded` | `USB endpoint budget exceeded: {msg}` | 使能组合的 function IN/OUT 端点数超过 RV1106 产品上限（IN≤6 / OUT≤5，不含 EP0） |

> `DeviceNotFound` 与 `FileNotFound` 的 `#[error(...)]` 前缀均为 `File not found`，需根据 `{msg}` 内容区分。

---

## 2. 各 Zenoh 接口的错误字段

| Zenoh Key | Response | 失败时 |
|-----------|----------|--------|
| `arkkvm/usb_devices/query/apply_switches` | `ApplySwitchesResponse` | `ok=false`, `error=to_string()`, 附带当前 `applied` |
| `arkkvm/usb_devices/query/apply_runtime_config` | `ApplyRuntimeConfigResponse` | `ok=false`, `error`, `error_code`, `retryable`, 附带当前 `applied` |
| `arkkvm/usb_devices/query/ums_control` | `UmsControlResponse` | `ok=false`, `error` |
| `arkkvm/usb_devices/query/get_usb_emulation_state` | `GetUsbEmulationStateResponse` | `ok=false`, `error` |
| `arkkvm/usb_devices/query/set_usb_emulation_state` | `SetUsbEmulationStateResponse` | `ok=false`, `error` |
| `arkkvm/usb_devices/query/get_mic_process_state` | `GetMicProcessStateResponse` | `ok=false`, `error` |
| `arkkvm/usb_devices/query/set_mic_process` | `SetMicProcessResponse` | `ok=false`, `error` |
| `arkkvm/usb_devices/query/get_switches` | `GetSwitchesResponse` | 无 UsbError 返回路径 |
| `arkkvm/usb_devices/query/get_udc_status` | `GetUdcStatusResponse` | 无 UsbError 返回路径 |

HID 事件（keyboard / absmouse / relmouse / wheel）为 Zenoh put，无 reply；仅在 control 服务停止时内部产生 `InvalidArgument("control service stopped")`。

### `apply_runtime_config` 的 `error_code`

按 `error` 字符串（小写）匹配，见 `classify_runtime_error`：

| 匹配条件 | `ApplyErrorCode` | `retryable` |
|----------|------------------|-------------|
| 含 `busy` / `timed out` / `timeout` / `recover` | `APPLY_ERROR_CODE_USB_GADGET_BUSY` | `true` |
| 含 `invalid` / `missing` / `endpoint budget` | `APPLY_ERROR_CODE_INVALID_ARGUMENT` | `false` |
| 其他 | `APPLY_ERROR_CODE_INTERNAL` | `false` |

### Zenoh 层协议错误（非 `UsbError`）

- `empty query payload`
- `invalid ApplySwitchesRequest protobuf: {e}`
- `invalid ApplyRuntimeConfigRequest protobuf: {e}`
- `invalid UmsControlRequest: {e}`
- `invalid SetUsbEmulationStateRequest: {e}`
- `invalid SetMicProcessRequest: {e}`

### `ums_control` manager 层纯字符串错误

不经过 `UsbError`，直接写入 `UmsControlResponse.error`：

- `unspecified ums operation`
- `get_mount_state requires ums_vm or ums_ft target`
- `unmount requires ums_vm or ums_ft target`
- `mount with empty path requires ums_vm or ums_ft target`
- `mount requires ums_vm or ums_ft target`
- `virtual media controller not initialized`
- `file transfer controller not initialized`

---

## 3. 各变体的具体消息

### `InvalidArgument`

**Control 服务通道**（`control/service.rs`）：

- `control service stopped`
- `control reply dropped`
- `control udc status reply dropped`
- `control emulation state reply dropped`
- `control mic process state reply dropped`
- `control mic process reply dropped`
- `control emulation set reply dropped`
- `control ums reply dropped`

**Apply 请求校验**：

- `missing usb_config in ApplyRuntimeConfigRequest`
- `missing usb_info in ApplyRuntimeConfigRequest`
- `missing switches in usb_info`
- `invalid vendor_id (expected hex u16): {value}`
- `invalid product_id (expected hex u16): {value}`

**Handler 注册**（内部，一般不传到 Zenoh）：

- `Change handler name({name}) already exists`
- `Lifecycle handler name({name}) already exists`

**UMS 控制器通道**（`devices/ums.rs`、`devices/ums1.rs`）：

- `invalid response: {:?}`
- `failed to send event: {:?}`
- `failed to receive response: {:?}`

**Sysfs / HID 解析**（`devices/mod.rs`）：

- `invalid u8 at {path}: {raw}`
- `invalid u16 at {path}: {raw}`
- `invalid hid dev format: {dev}`
- `invalid hid dev minor: {dev}`
- `failed to open {path}, error: {:?}`

### `UDCError`

- `default_udc()` 失败时的底层错误字符串
- `init inotify failed: {e}`
- `add watch for UDC state failed: {e}`
- `spawn udc watch thread failed: {e}`
- `USB gadget busy: timed out waiting UDC recover (last state: {:?})`

### `GadgetError`

- `USB gadget operation in progress`（gadget 操作锁竞争）
- `USB emulation disabled`
- `new_gadget.bind()` 底层错误字符串
- `failed to create configfs dir: {e}`
- `failed to read /proc/mounts: {e}`
- `failed to execute mount for configfs: {e}`
- `mount configfs failed with status: {status}`
- `uac sync command failed: {e}`
- `uac sync join failed: {e}`
- `uac sync ack timeout: {e}`
- `uac stop failed: {e}`
- `uac stop join failed: {e}`
- `uac stop ack timeout: {e}`

### `ChangeRejected`

**ChangeHandler 拒绝**（UMS 已挂载，不可重建 gadget）：

- `ArkKVM Virtual Media is busy`
- `ArkKVM File Transfer is busy`

**UMS 运行时操作**：

- `USBGadget is updating`
- `{inquiry_string} is busy`（switch_mode 时）
- `{inquiry_string} is already mounted`（换路径挂载时）

其中 `{inquiry_string}` 常见值为：

- `ArkKVM Virtual Media`（虚拟 CD/磁盘）
- `ArkKVM File Transfer`（文件传输 U 盘）

**Apply 路径预检**（`control/service.rs`）：

- `virtual media is mounted, cannot change image path`
- `file transfer storage is mounted, cannot change image path`

**自定义 ChangeHandler**：`ChangeResponse::Reject(reason)` 中的 `reason` 原样透传。

### `DeviceNotEnabled`

- `ArkKVM Virtual Media`
- `ArkKVM File Transfer`

### `DeviceNotFound`

- `gadget functions dir not found: /sys/kernel/config/usb_gadget/.../functions`
- `mass_storage lun with inquiry_string "..." not found`
- LUN `file` 节点路径（节点不存在）
- `hid function {path} has empty dev (not bound?)`
- `hid function with protocol={p}, subclass={s}, report_length={r} not found`

### `FileNotFound`

- 用户传入的镜像文件路径（`Path::exists()` 为 false）

### `IoError`

- `failed to read {path}: {:?}`
- `failed to read dir entry: {:?}`
- `failed to read hid dev: {:?}`
- `failed to write file {path}, error: {:?}`

### `EndpointBudgetExceeded`

`apply_switches` 预检（unbind 之前）拒绝超限组合：

- `in={requested}/{MAX_FUNCTION_IN_EPS} out={requested}/{MAX_FUNCTION_OUT_EPS}`

例如：`USB endpoint budget exceeded: in=8/6 out=4/5`。

---

## 4. WebRTC 返回给前端的错误格式

前端通过 WebRTC **Data Channel** 与 arkkvm 通信。USB 相关错误最终到达前端的路径为：

```text
usb_devices UsbError → Zenoh Protobuf error 字符串
  → arkkvm anyhow::Error
  → JSON-RPC error（rpc 通道）
  → 浏览器
```

相关实现：

- JSON-RPC 处理：[`arkkvm/src/jsonrpc.rs`](../../../arkkvm/src/jsonrpc.rs)
- Data Channel 路由：[`arkkvm/src/data_channel.rs`](../../../arkkvm/src/data_channel.rs)
- USB 业务封装：[`arkkvm/src/hardware/usb/mod.rs`](../../../arkkvm/src/hardware/usb/mod.rs)、[`arkkvm/src/services/usb.rs`](../../../arkkvm/src/services/usb.rs)

### 4.1 Data Channel 与是否返回错误

| 通道 label | 用途 | USB 错误是否回传前端 |
|------------|------|---------------------|
| `rpc` | JSON-RPC 请求/响应 | **是**（见 4.2） |
| `input` / `input_unstable` | 高频 HID 输入 | **否**（handler 失败仅写服务端日志） |
| `disk` | WebRTC 虚拟盘读数据 | **否**（错误在 `mountWithWebRTC` 等 RPC 中体现） |
| `rpc` 事件推送 | 状态通知 | **否**（无 error 字段，见 4.5） |

### 4.2 JSON-RPC 错误响应格式（`rpc` 通道）

请求格式：

```json
{ "jsonrpc": "2.0", "method": "<方法名>", "params": { ... }, "id": 1 }
```

**成功**：

```json
{ "jsonrpc": "2.0", "result": <值或 null>, "id": 1 }
```

**失败**（handler 返回 `Err` 时统一映射）：

```json
{
  "jsonrpc": "2.0",
  "error": {
    "code": -32603,
    "message": "Internal error",
    "data": "<完整错误字符串>"
  },
  "id": 1
}
```

其他 JSON-RPC 标准错误（与 USB 无直接关系，但可能在参数解析阶段出现）：

| code | message | data |
|------|---------|------|
| `-32700` | `Parse error` | 无 |
| `-32601` | `Method not found` | 无 |

> 所有 USB 业务失败目前都走 **`-32603` + `data`**；sidecar 的 `UsbError` 变体信息不会单独出现在 `code` 字段，只在 `data` 字符串中保留（通常是 `Change rejected by upper layer: ...` 等完整 Display 文本）。

**notification**（无 `id` 的请求）：无论成功或失败，**都不会**发送 response（用于高频 input 类方法）。

### 4.3 USB 相关 RPC 方法与 `error.data` 来源

| RPC method | 触达 sidecar 的方式 | `error.data` 典型内容 |
|------------|----------------------|----------------------|
| `setUsbDevices` | `apply_runtime_config` | `usb_devices runtime apply rejected: {sidecar error}` |
| `setUsbConfig` | `apply_runtime_config` | 同上 |
| `setUsbEmulationState` | `set_usb_emulation_state` | `set_usb_emulation_state rejected: {sidecar error}` |
| `setMicrophoneEmulation` | `set_mic_process` + 本地 mic 服务 | `set_mic_process rejected: ...` / `microphone device is not enabled` / `USB service not initialized` |
| `setCameraEmulation` | `apply_runtime_config`（经 `reboot_usb_manager_by_device`） | `usb_devices runtime apply rejected: ...` |
| `setFileTransfer` | `apply_runtime_config` | 同上；若需先卸载 FT 则可能含 `ums_control failed: ...` |
| `mountWithHTTP` | `ums_control`（VM LUN）+ 本地 NBD/HTTP | `failed to set mass storage image: ums_control failed: {sidecar error}` 或本地 `another virtual media is already mounted` 等 |
| `mountWithWebRTC` | 同上 | 同上；另可能含 `failed to set mass storage mode: ums_control failed: ...` |
| `mountWithStorage` | `ums_control` | `failed to set mass storage image: ums_control failed: {sidecar error}` |
| `unmountImage` | `ums_unmount_vm` | 通常返回成功；sidecar 卸载失败仅 warn，不阻断 RPC |
| `mountWithFileImg` | `ums_mount_ft` | `failed to set mass storage image: ums_control failed: ...` / `image file not found` |
| `unmountWithFileImg` | `ums_unmount_ft` | `ums_control failed: {sidecar error}` |
| `setMassStorageMode` | `ums_switch_vm_mode` | `ums_control failed: {sidecar error}` |
| `keyboardReport` / `absMouseReport` / `relMouseReport` / `wheelReport` | Zenoh put（无 reply） | **rpc 通道**：`USB service not initialized`；**input 通道**：无响应 |

查询类方法（`getUsbDevices`、`getUsbEmulationState`、`getUSBState` 等）失败时同样走 `-32603`，但 sidecar 错误较少触发。

### 4.4 `error.data` 字符串构成规则

#### A. 经 `apply_runtime_config` 的配置类错误

arkkvm 在 [`reconcile_usb_runtime`](../../../arkkvm/src/hardware/usb/mod.rs) 中处理 sidecar 响应：

| 场景 | `error.data` 格式 |
|------|------------------|
| Zenoh 无响应 / 传输失败 | `usb_devices runtime apply failed: {transport}`，如 `no reply received from usb_devices runtime apply`、`zenoh runtime get failed: ...` |
| sidecar 业务拒绝 | `usb_devices runtime apply rejected: {ApplyRuntimeConfigResponse.error}` |
| 重试耗尽 | `usb_devices runtime apply exhausted retries` |

其中 `{ApplyRuntimeConfigResponse.error}` 即本文档第 1–3 节的 `UsbError.to_string()` 或协议错误字符串。sidecar 的 `retryable` / `error_code` **不会**透传到 JSON-RPC，arkkvm 仅在内部决定是否重试。

#### B. 经 `ums_control` 的挂载/卸载类错误

[`UsbClient::ums_control`](../../../arkkvm/src/services/usb.rs) 失败时：

```text
ums_control failed: {UmsControlResponse.error}
```

`{UmsControlResponse.error}` 可能是：

- 完整 `UsbError` Display（如 `Change rejected by upper layer: ArkKVM Virtual Media is busy`）
- manager 纯字符串（如 `virtual media controller not initialized`）

经 `storage.rs` 包装后常见形式：

```text
failed to set mass storage image: ums_control failed: Change rejected by upper layer: ...
failed to set mass storage mode: ums_control failed: ...
```

#### C. arkkvm 本地错误（未到达 sidecar）

| 消息 | 触发场景 |
|------|----------|
| `USB service not initialized` / `UsbClient not initialized` | sidecar 未就绪 |
| `USB sidecar not available` | storage 模块 require_usb 失败 |
| `Missing required parameters` | RPC params 缺失 |
| `microphone device is not enabled` | 开 mic 进程但 USB mic 开关未开 |
| `another virtual media is already mounted` | 重复挂载 VM 镜像 |
| `image file not found` | FT 镜像文件不存在 |
| `invalid filename` | 本地镜像文件名非法 |
| `Unsupported file transfer target: ...` | mountWithFileImg 参数错误 |

#### D. HID 输入

- **`rpc` 通道**调用 `keyboardReport` 等：失败时返回 `-32603`，`data` 多为 `USB service not initialized` 或 Zenoh put 失败信息。
- **`input` / `input_unstable` 通道**：错误**不回传**前端，仅服务端 `error!` 日志。

#### E. WebRTC 虚拟盘（`disk` 通道）

`disk` 通道本身无 JSON-RPC 错误包；读盘失败会在 `mountWithWebRTC` 执行过程中触发，最终仍通过 **`mountWithWebRTC` 的 RPC 错误** 返回，例如：

- `failed to set mass storage image: ums_control failed: ...`（sidecar 挂载失败）
- `failed to set mass storage mode: ums_control failed: ...`
- `nbd device not available`
- `timeout waiting for webrtc disk data`（disk 通道 5s 内未收到数据）
- `disk channel not ready`

### 4.5 WebRTC 事件推送（非错误）

以下经 `rpc` 通道推送 JSON-RPC **notification**（无 `id`、无 `error` 字段），用于状态同步：

| method | params | 含义 |
|--------|--------|------|
| `usbState` | `"configured"` 等 UDC sysfs 字符串 | UDC 物理连接状态 |
| `usbStateChanged` | `{ "devices": {...}, "emulationEnabled": bool }` | 设备开关 + 仿真状态 |
| `keyboardLedState` | `{ numLock, capsLock, scrollLock, ... }` | 键盘 LED |

### 4.6 前端解析建议

1. 判断 `response.error` 是否存在；存在则读取 **`error.data`**（若无 `data` 则读 `error.message`）。
2. 不要依赖 JSON-RPC `code` 区分 `UsbError` 变体；需对 `data` 字符串做前缀/关键词匹配，例如：
   - `Change rejected by upper layer:` → 业务拒绝，可提示用户卸载镜像或等待 gadget 就绪
   - `USB endpoint budget exceeded:` → 使能组合超过板端 USB 端点上限，需关闭部分设备后再试
   - `ums_control failed:` → 挂载/卸载失败
   - `usb_devices runtime apply rejected:` → 配置 apply 失败
   - `USB service not initialized` → sidecar 未启动
3. sidecar 的 `ApplyErrorCode` / `retryable` 仅在 arkkvm 内部重试逻辑中使用，**前端 RPC 层看不到**。

---

## 5. 维护说明

- 新增 `UsbError` 变体或消息时，请同步更新第 1–3 节。
- 新增 USB 相关 JSON-RPC 方法或改变错误包装方式时，请同步更新第 4 节。
- sidecar 层为扁平化字符串；`apply_runtime_config` 的 `error_code` / `retryable` 不传递到 WebRTC 前端。
