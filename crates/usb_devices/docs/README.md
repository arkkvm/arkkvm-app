# USB Devices 设计文档

本目录包含 `crates/usb_devices` 项目的设计说明。该项目基于 `usb-gadget` crate 重构，旨在提供一个高度可定制、支持动态配置的 USB 虚拟设备管理服务。

## 文档列表

### [ARCHITECTURE.md](./ARCHITECTURE.md)

**架构设计文档** — 项目的整体架构、边界约定与演进目标。

包含内容：

- 项目概述与目标（设备范围、UAC1 / UVC 边界、IO 与访问边界）
- 基于 `usb-gadget` 的分层与术语（Manager、Controller、`xxxDevice`、工作线程模型）
- 动态使能与生命周期（Unbind → Rebuild → Bind）
- 各虚拟设备（HID、UMS、UAC1 等）在架构中的职责与约束
- USB 基础信息（Base Info）与 Strict Mode
- 状态管理、事件与跨进程通信约定

**API 与实现细节**：以 `src/manager.rs` 及各 `devices/*` 实现为准；架构文档中与代码命名不一致时，以实现为准。

### [ERRORS.md](./ERRORS.md)

**错误参考** — sidecar `UsbError`、Zenoh 错误字段、WebRTC JSON-RPC 返回格式，以及具体错误消息清单。

## 核心特性

本项目专注于实现以下核心 USB 虚拟设备，并剔除无关协议（如 ADB、MTP 等）：

1. **HID 设备**：
   - 绝对鼠标（独立设备）
   - 键盘 + 相对鼠标（复合设备）
2. **Mass Storage (UMS)**：
   - 虚拟 CD / 磁盘（支持运行时动态切换 CD/Disk 模式）
   - 虚拟 U 盘（文件传输）
3. **UAC1 (音频)**：
   - 虚拟麦克风（仅 Capture，无 Playback）
4. **UVC (视频)**：
   - 虚拟摄像头（开关位可存在；实现边界见 ARCHITECTURE）
5. **Network adapter (USB Network)**：
   - CDC NCM 或 RNDIS（互斥，由 `adapter_type` 选择）；板端 L3 由 arkkvm `UsbDevices.network_adapter.l3_config` 配置
   - 公共 DHCP server 与 L3 生命周期对齐；`enable=false` 时停止 DHCP
   - **不做** NAT / eth 互通；不自动按 OS 选类型

## 关键设计原则

1. **拥抱生态**：全面废弃手动操作 ConfigFS 的代码，底层强依赖 `usb-gadget` crate 提供的 Builder API。
2. **动态使能**：通过「解绑(Unbind) → 内存重构(Rebuild) → 绑定(Bind)」的生命周期，实现设备组合和基础信息的安全动态切换，避免 ConfigFS 状态残留。
3. **严格模式 (Strict Mode)**：引入 `strict_mode`（默认 false），允许在业务层控制 USB 规范的严格校验程度。

## 维护信息

- **版本**：v2.0 (基于 usb-gadget 重构版)
- **维护者**：ArkKVM Team
